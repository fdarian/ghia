//! The gpui half of text selection: the per-frame registry, the wash geometry,
//! and the window-level mouse and key listeners.
//!
//! Ported from Comet, MIT.
//! Upstream: https://github.com/zeronsh/comet/blob/main/crates/ui/src/markdown/render.rs
//! Reviewed fixes:
//! - https://github.com/zeronsh/comet/commit/f6911c311dc654734d31bc3097a84fb73659939f
//! - https://github.com/zeronsh/comet/commit/3536a3702ca405fec1321e95f54e280240c5d38f
//!
//! Why the registry is rebuilt during **paint** rather than during build:
//! a `list()` or `uniform_list()` decides at paint time which rows exist. Comet
//! learned this the hard way; do not move registration into `build_element`.
//!
//! The registry is in PAINT order, which is not document order: gpui lifts a
//! positioned element, so its text registers after the siblings that follow it.
//! Hit testing wants paint order (the topmost text wins). Selection and copy
//! want document order, so each entry carries a [`selection::DocPos`] and
//! `resolve_drag` sorts by it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use parking_lot::Mutex;

use gpui::{
    canvas, div, point, prelude::*, px, quad, size, BorderStyle, Bounds, Hsla, SharedString,
    StyledText, TextLayout, TextRow, TextRun, TransformationMatrix, Window, WindowId,
};

use crate::automation::{moved_matrix, window_point_in};

use super::in_place::InPlace;
use super::leaf::Glyphs;
use super::selection::{self, SelectionState};
use crate::tape::{Kind, Layered};

/// Shared selection state. `GpuixView` and `GpuixRenderer` both hold clones, and
/// so does every paint closure.
///
/// `Arc<Mutex<..>>` rather than `Rc<RefCell<..>>`: napi requires `GpuixRenderer`
/// to be `Send`, and the renderer needs a handle so `getSelectedText()` works
/// without an App context. All real access is single-threaded, so the mutex is
/// always uncontended.
pub type SharedSelection = Arc<Mutex<SelectionState>>;

/// One painted text element, registered per frame in paint order.
#[derive(Clone)]
pub(crate) struct RegEntry {
    pub(crate) key: Arc<str>,
    pub(crate) doc: selection::DocPos,
    pub(crate) text: SharedString,
    pub(crate) layout: TextLayout,
    /// See [`selection::RegisteredText::group`].
    group: Option<u64>,
    /// See [`selection::RegisteredText::line`].
    line: Option<Arc<str>>,
    /// See [`selection::RegisteredText::cell`].
    cell: Option<selection::TableCell>,
    /// See [`selection::RegisteredText::holes`].
    holes: Arc<[Range<usize>]>,
    /// From the space `layout` is in to the window: a press hits the text where it is drawn.
    pub(crate) to_window: TransformationMatrix,
    /// The bytes the node selection washed, which a replay of the text puts back with it.
    pub(crate) node_wash: Vec<Range<usize>>,
    /// The caret of the editing host that this paragraph painted, in the space of `layout`.
    pub(crate) caret: Option<Bounds<gpui::Pixels>>,
}

impl RegEntry {
    /// The window point in the space of `layout`, `None` where a transform flattens the text.
    fn local(&self, position: gpui::Point<gpui::Pixels>) -> Option<gpui::Point<gpui::Pixels>> {
        window_point_in(&self.to_window, position)
    }

    /// How much the transform scales a length, so that a distance in the space of `layout` can be
    /// compared with one in another text's.
    fn scale(&self) -> f32 {
        let [[a, b], [c, d]] = self.to_window.linear();
        (a * d - b * c).abs().sqrt()
    }
}

/// The text elements and the start regions painted this frame, with where they are, as text.
pub(crate) fn describe_registries(window: WindowId) -> String {
    use std::fmt::Write as _;

    with_frame(window, |frame| {
        let mut out = String::new();
        for entry in frame.registry() {
            writeln!(out, "{}", describe_text(entry, &entry.doc, true, gpui::Point::default())).ok();
        }
        for region in frame.start_regions() {
            writeln!(out, "start region {} {:?} {} {:?}", region.id, region.bounds, region.selectable, region.to_window).ok();
        }
        out
    })
}

/// A frame moved the rows of a list in place: what each of the roots (the lists `roots` hold) wrote here is `by` further.
pub(crate) fn shift(window: WindowId, roots: &[&rustc_hash::FxHashSet<u64>], by: gpui::Point<gpui::Pixels>) {
    with_frame(window, |frame| {
        for held in roots {
            frame.registry.shift(held, by, |entry, by| entry.to_window = moved_matrix(entry.to_window, by));
            frame.start_regions.shift(held, by, |region, by| {
                region.bounds.origin += by;
                region.to_window = moved_matrix(region.to_window, by);
            });
        }
    });
}

/// A subtree that was replayed puts back what it wrote here: the registries keep it until they are
/// read (see [`Layered`]).
pub(crate) fn publish(window: WindowId, live: &crate::tape::Live) {
    if [Kind::Text, Kind::StartRegion, Kind::Painted].iter().all(|kind| !live.has(*kind)) {
        return;
    }
    with_frame(window, |frame| {
        if live.has(Kind::Text) {
            frame.registry.push_live(live.clone());
        }
        if live.has(Kind::StartRegion) {
            frame.start_regions.push_live(live.clone());
        }
        if live.has(Kind::Painted) {
            frame.painted.push_live(live.clone());
        }
    });
}

/// A patch laid out the root whose last build wrote the lists `old` again, and `new` is what it
/// wrote: the registries give the one for the other, in the place of the first.
pub(crate) fn replace(window: WindowId, old: &crate::tape::Roots, new: &[crate::tape::Live]) {
    with_frame(window, |frame| {
        frame.registry.replace(old, new, Kind::Text, reg_entry);
        frame.start_regions.replace(old, new, Kind::StartRegion, start_region);
        frame.painted.replace(old, new, Kind::Painted, painted_text_of);
    });
}

/// [`replace`] for a root that is where it was and has another path in the document: the text writes of the lists `old` are written
/// again under it.
pub(crate) fn renumber(window: WindowId, old: &crate::tape::Roots, new: &[crate::tape::Live]) {
    with_frame(window, |frame| frame.registry.replace(old, new, Kind::Text, reg_entry));
}

/// How many writes and replays each registry of `window` holds, in the order text, start regions, painted text, paragraphs.
#[cfg(feature = "test-support")]
pub(crate) fn registry_slots(window: WindowId) -> [usize; 4] {
    let (text, start_regions, painted) = with_frame(window, |frame| (frame.registry.slots(), frame.start_regions.slots(), frame.painted.slots()));
    [text, start_regions, painted, super::inline_hit::paragraph_slots(window)]
}

/// A frame brought rows in, and what they wrote is at the end of the registries: it goes where the rows of
/// each of `rows` (in the order of the list) are.
pub(crate) fn order_by_rows(window: WindowId, rows: &crate::tape::RowIndex) {
    with_frame(window, |frame| {
        frame.registry.order_by_rows(rows, Kind::Text, reg_entry);
        frame.start_regions.order_by_rows(rows, Kind::StartRegion, start_region);
        frame.painted.order_by_rows(rows, Kind::Painted, painted_text_of);
    });
}

/// The entry a text write stands for in the frame: the write holds the position as seen from the root that recorded it,
/// and the frame has it under the path the root has now.
fn reg_entry(data: &dyn std::any::Any, offset: gpui::Point<gpui::Pixels>, base: crate::tape::DocBase<'_>) -> RegEntry {
    let entry = &data.downcast_ref::<(WindowId, RegEntry)>().expect("a text write holds its entry").1;
    RegEntry { to_window: moved_matrix(entry.to_window, offset), doc: base.place(&entry.doc), ..entry.clone() }
}

fn start_region(data: &dyn std::any::Any, offset: gpui::Point<gpui::Pixels>, _: crate::tape::DocBase<'_>) -> StartRegion {
    let (_, id, bounds, selectable, to_window) = data.downcast_ref::<StartRegionWrite>().expect("a start region write holds its box");
    StartRegion {
        id: *id,
        bounds: Bounds::new(bounds.origin + offset, bounds.size),
        selectable: *selectable,
        to_window: moved_matrix(*to_window, offset),
    }
}

fn painted_text_of(data: &dyn std::any::Any, _: gpui::Point<gpui::Pixels>, _: crate::tape::DocBase<'_>) -> SharedString {
    data.downcast_ref::<(WindowId, SharedString)>().expect("a painted text write holds its text").1.clone()
}

impl Frame {
    fn registry(&mut self) -> &[RegEntry] {
        self.registry_mut()
    }

    fn registry_mut(&mut self) -> &mut [RegEntry] {
        self.registry.all_mut(Kind::Text, reg_entry)
    }

    fn start_regions(&mut self) -> &[StartRegion] {
        self.start_regions_mut()
    }

    fn start_regions_mut(&mut self) -> &mut [StartRegion] {
        self.start_regions.all_mut(Kind::StartRegion, start_region)
    }

    fn painted(&mut self) -> &[SharedString] {
        self.painted.all(Kind::Painted, painted_text_of)
    }
}

/// Full element box that owns whether a press may start a selection.
///
/// `userSelect: "none"` chrome and native inputs register `selectable: false`
/// so a same-row nearest-text clamp cannot steal their press. An explicit
/// `userSelect: "text"` island registers `true` and can override an ancestor.
struct StartRegion {
    /// The element whose box it is.
    id: u64,
    bounds: Bounds<gpui::Pixels>,
    selectable: bool,
    /// From the space `bounds` is in to the window.
    to_window: TransformationMatrix,
}

type StartRegionWrite = (WindowId, u64, Bounds<gpui::Pixels>, bool, TransformationMatrix);

/// One highlight wash painted this frame, with the boxes it actually drew.
///
/// The rects are the point: a quad is invisible to `getPaintedText()`, and a
/// match that soft-wraps must produce two boxes. Without the geometry the only
/// way to assert that is a screenshot.
#[derive(Clone, Debug)]
pub struct PaintedHighlight {
    pub element_id: u64,
    pub sub: usize,
    pub text: SharedString,
    /// UTF-16 code-unit offsets, so JS can slice `text` directly.
    pub start: usize,
    pub end: usize,
    pub active: bool,
    /// `(x, y, width, height)` per visual row.
    pub rects: Vec<(f32, f32, f32, f32)>,
}

/// What one window painted this frame.
#[derive(Default)]
struct Frame {
    registry: Layered<RegEntry>,
    start_regions: Layered<StartRegion>,
    /// Every string painted this frame, selectable or not, in paint order.
    ///
    /// Native elements draw their text inside gpui, so it never appears in the
    /// retained tree and `getAllText()` cannot see it. Without this log the only
    /// way to assert what `<code-block>` or `<diff>` rendered is a screenshot, which
    /// tells you something changed but never what.
    painted: Layered<SharedString>,
    /// Same idea for highlight washes. See [`PaintedHighlight`].
    highlights: Vec<PaintedHighlight>,
}

thread_local! {
    /// By window, because every window runs the frame reset on this thread and a
    /// window's frame must not clear another's.
    static FRAMES: RefCell<HashMap<WindowId, Frame>> = RefCell::new(HashMap::new());
}

/// Runs `read` on the frame of `window`. Never nest calls: the map is borrowed.
fn with_frame<R>(window: WindowId, read: impl FnOnce(&mut Frame) -> R) -> R {
    FRAMES.with(|frames| read(frames.borrow_mut().entry(window).or_default()))
}

fn frame_reset(window: WindowId) {
    FRAMES.with(|frames| frames.borrow_mut().insert(window, Frame::default()));
}

/// The window closed: its frame goes, and a later window with the same id starts from none.
pub(crate) fn forget_window(window: WindowId) {
    FRAMES.with(|frames| frames.borrow_mut().remove(&window));
}

#[cfg(test)]
pub(crate) fn holds_frame(window: WindowId) -> bool {
    FRAMES.with(|frames| frames.borrow().contains_key(&window))
}

/// A zero-size canvas that clears the per-frame registries and installs the
/// frame's mouse listeners. Paint it FIRST in the root, before
/// any text, so each frame holds exactly that frame's visible text elements
/// in paint order.
pub fn selection_frame_reset(
    selection: SharedSelection,
    editing: crate::editing::pointer::EditingPointer,
    on_drag_move: impl Fn(WindowId, gpui::Point<gpui::Pixels>, &mut gpui::App) + 'static,
    on_drag_end: impl Fn(&mut gpui::App) + 'static,
) -> impl IntoElement {
    canvas(
        // Prepaint, not paint: every run announces its find matches in prepaint, and the
        // reset canvas is the first to prepaint.
        |_, window, _| super::search::ordinal_frame_reset(window.window_handle().window_id()),
        move |_, _, window, _| {
            let id = window.window_handle().window_id();
            frame_reset(id);
            super::inline_hit::frame_reset(id);
            register_down_listener(window, &selection);
            register_drag_listeners(window, &selection, editing.clone(), on_drag_move, on_drag_end);
        },
    )
    .absolute()
    .w(px(0.0))
    .h(px(0.0))
}

/// Record a selection-start region from an element's painted box.
///
/// Only `track_host_bounds` calls this, so a start region is
/// always the same box automation already uses. Last painted region that contains the point wins.
pub fn record_start_region(window: WindowId, id: u64, bounds: Bounds<gpui::Pixels>, selectable: bool, to_window: TransformationMatrix) {
    crate::tape::write(
        Kind::StartRegion,
        (window, id, bounds, selectable, to_window),
        |(window, id, bounds, selectable, to_window)| push_start_region(*window, *id, *bounds, *selectable, *to_window),
        |(_, id, bounds, selectable, to_window), offset| {
            format!(
                "start region {id} {:?} {selectable} {:?}",
                Bounds::new(bounds.origin + offset, bounds.size),
                moved_matrix(*to_window, offset)
            )
        },
    );
}

fn push_start_region(window: WindowId, id: u64, bounds: Bounds<gpui::Pixels>, selectable: bool, to_window: TransformationMatrix) {
    with_frame(window, |frame| {
        frame.start_regions.push(StartRegion { id, bounds, selectable, to_window })
    });
}

/// Whether two [`record_start_region`] writes say the same, apart from the transforms around the element.
pub(crate) fn same_start_region_apart_from_transform(
    left: &dyn std::any::Any,
    left_offset: gpui::Point<gpui::Pixels>,
    right: &dyn std::any::Any,
    right_offset: gpui::Point<gpui::Pixels>,
) -> bool {
    let (_, left_id, left_bounds, left_selectable, _) = left.downcast_ref::<StartRegionWrite>().expect("a start region write holds its box");
    let (_, right_id, right_bounds, right_selectable, _) = right.downcast_ref::<StartRegionWrite>().expect("a start region write holds its box");
    left_id == right_id
        && left_selectable == right_selectable
        && Bounds::new(left_bounds.origin + left_offset, left_bounds.size) == Bounds::new(right_bounds.origin + right_offset, right_bounds.size)
}

/// What a [`record_start_region`] write says, apart from the transforms around the element.
#[cfg(test)]
pub(crate) fn describe_start_region_apart_from_transform(data: &dyn std::any::Any, offset: gpui::Point<gpui::Pixels>) -> String {
    let (_, id, bounds, selectable, _) = data.downcast_ref::<StartRegionWrite>().expect("a start region write holds its box");
    format!("start region {id} {:?} {selectable}", Bounds::new(bounds.origin + offset, bounds.size))
}

/// Gives the start region that a patch painted again the matrix it was painted through, which an
/// animation of a transform changes at every tick without a build.
///
/// `old` is the lists the root wrote into when it was last built whole: what it wrote is where the registry has the entries to
/// change, and a page of many roots has many more entries than a patch has roots. Without it, or when none of the root's entries
/// has the key, every entry is asked.
pub(crate) fn publish_captured_start_region(old: Option<&crate::tape::Roots>, data: &dyn std::any::Any, offset: gpui::Point<gpui::Pixels>) {
    let (window, id, _, _, to_window) = data.downcast_ref::<StartRegionWrite>().expect("a start region write holds its box");
    let to_window = moved_matrix(*to_window, offset);
    with_frame(*window, |frame| {
        let mut set = 0;
        if let Some(old) = old {
            frame.start_regions.for_each_held_mut(old, Kind::StartRegion, start_region, |region| {
                if region.id == *id {
                    region.to_window = to_window;
                    set += 1;
                }
            });
            #[cfg(test)]
            assert_eq!(set, frame.start_regions_mut().iter().filter(|region| region.id == *id).count(), "the root's own start regions are all there are of the id");
        }
        if set == 0 {
            for region in frame.start_regions_mut().iter_mut().filter(|region| region.id == *id) {
                region.to_window = to_window;
            }
        }
    });
}

/// Whether two text writes say the same, apart from the transforms around the element, the layout of each `moved` as given.
pub(crate) fn same_text_apart_from_transform(
    left: &dyn std::any::Any,
    left_doc: &selection::DocPos,
    left_moved: gpui::Point<gpui::Pixels>,
    right: &dyn std::any::Any,
    right_doc: &selection::DocPos,
    right_moved: gpui::Point<gpui::Pixels>,
) -> bool {
    let (left, right) = (&text_write(left).1, &text_write(right).1);
    let moved_bounds = |entry: &RegEntry, moved: gpui::Point<gpui::Pixels>| {
        let bounds = entry.layout.bounds();
        Bounds::new(bounds.origin + moved, bounds.size)
    };
    left.key == right.key
        && left_doc == right_doc
        && left.text == right.text
        && moved_bounds(left, left_moved) == moved_bounds(right, right_moved)
        && left.group == right.group
        && left.line == right.line
        && left.cell == right.cell
        && left.holes == right.holes
        && left.node_wash == right.node_wash
        && left.caret == right.caret
}

/// Whether two [`log_painted_text`] writes log the same text.
pub(crate) fn same_painted_text(left: &dyn std::any::Any, right: &dyn std::any::Any) -> bool {
    let (left, right) = (painted_write(left), painted_write(right));
    left.1 == right.1
}

fn painted_write(data: &dyn std::any::Any) -> &(WindowId, SharedString) {
    data.downcast_ref().expect("a painted text write holds its window and its text")
}

/// What a text write says, apart from the transforms around the element.
#[cfg(test)]
pub(crate) fn describe_text_apart_from_transform(data: &dyn std::any::Any, base: &crate::tape::DocBase<'_>, moved: gpui::Point<gpui::Pixels>) -> String {
    let entry = &text_write(data).1;
    describe_text(entry, &base.place(&entry.doc), false, moved)
}

/// What a text write says, its position seen from the base of the list it is read from.
pub(crate) fn describe_text_write(data: &dyn std::any::Any, base: &crate::tape::DocBase<'_>) -> String {
    let entry = &text_write(data).1;
    describe_text(entry, &base.place(&entry.doc), true, gpui::Point::default())
}

/// Where in the document a text write is, as seen from the root that recorded it.
pub(crate) fn text_write_position(data: &dyn std::any::Any) -> &selection::DocPos {
    &text_write(data).1.doc
}

/// Gives the text that a patch painted again the matrix it was painted through, as for
/// [`publish_captured_start_region`].
pub(crate) fn publish_captured_text(old: Option<&crate::tape::Roots>, data: &dyn std::any::Any, offset: gpui::Point<gpui::Pixels>) {
    let (window, painted) = text_write(data);
    let to_window = moved_matrix(painted.to_window, offset);
    with_frame(*window, |frame| {
        let mut set = 0;
        if let Some(old) = old {
            frame.registry.for_each_held_mut(old, Kind::Text, reg_entry, |entry| {
                if entry.key == painted.key {
                    entry.to_window = to_window;
                    set += 1;
                }
            });
            #[cfg(test)]
            assert_eq!(set, frame.registry_mut().iter().filter(|entry| entry.key == painted.key).count(), "the root's own texts are all there are of the key");
        }
        if set == 0 {
            for entry in frame.registry_mut().iter_mut().filter(|entry| entry.key == painted.key) {
                entry.to_window = to_window;
            }
        }
    });
}

fn text_write(data: &dyn std::any::Any) -> &(WindowId, RegEntry) {
    data.downcast_ref().expect("a text write holds its entry")
}

fn describe_text(entry: &RegEntry, doc: &selection::DocPos, with_matrix: bool, moved: gpui::Point<gpui::Pixels>) -> String {
    let bounds = entry.layout.bounds();
    let bounds = Bounds::new(bounds.origin + moved, bounds.size);
    let matrix = if with_matrix { format!(" {:?}", entry.to_window) } else { String::new() };
    let node_wash = if entry.node_wash.is_empty() { String::new() } else { format!(" node wash {:?}", entry.node_wash) };
    let caret = entry.caret.map_or_else(String::new, |caret| format!(" caret {caret:?}"));
    format!(
        "text {} {:?} {:?} {:?} {:?} {:?} {:?}{node_wash}{caret}{matrix}",
        entry.key,
        doc,
        entry.text,
        bounds,
        entry.group,
        entry.line,
        entry.cell,
    ) + &(if entry.holes.is_empty() { String::new() } else { format!(" holes {:?}", entry.holes) })
}

/// Last painted start region that contains `position`.
fn start_region_at(window: WindowId, position: gpui::Point<gpui::Pixels>) -> Option<bool> {
    with_frame(window, |frame| {
        frame
            .start_regions()
            .iter()
            .rev()
            .find(|region| {
                window_point_in(&region.to_window, position).is_some_and(|local| region.bounds.contains(&local))
            })
            .map(|region| region.selectable)
    })
}

/// Every string `window` painted in its last frame, in paint order. Test-facing.
pub fn painted_text(window: WindowId) -> Vec<String> {
    with_frame(window, |frame| {
        frame.painted().iter().map(|s| s.to_string()).collect()
    })
}

/// Every highlight wash `window` painted in its last frame, in paint order. Test-facing.
pub fn painted_highlights(window: WindowId) -> Vec<PaintedHighlight> {
    with_frame(window, |frame| frame.highlights.clone())
}

/// The paragraphs of `window`'s last frame that the node selection washed or put its caret in, with the
/// bytes of each. Test-facing.
pub(crate) fn node_washed(window: WindowId) -> Vec<RegEntry> {
    with_frame(window, |frame| {
        frame.registry().iter().filter(|entry| !entry.node_wash.is_empty() || entry.caret.is_some()).cloned().collect()
    })
}

/// Byte offset to UTF-16 code-unit offset, so the log speaks JS's units.
fn utf16_offset(text: &str, byte: usize) -> usize {
    text[..byte.min(text.len())]
        .chars()
        .map(char::len_utf16)
        .sum()
}

/// Record text painted by a custom element that owns its text layout.
pub fn log_painted_text(window: WindowId, text: SharedString) {
    crate::tape::write(
        Kind::Painted,
        (window, text),
        |(window, text)| with_frame(*window, |frame| frame.painted.push(text.clone())),
        |(_, text), _| format!("painted {text:?}"),
    );
}

/// Text that is deliberately NOT selectable: line-number gutters, language
/// tags, diff file headers. It still lands in the paint log so tests can assert
/// on it, but a drag across the block never copies it.
pub fn chrome_text(text: SharedString, runs: Option<Vec<TextRun>>) -> gpui::AnyElement {
    let styled = match runs {
        Some(runs) => StyledText::new(text.clone()).with_runs(runs),
        None => StyledText::new(text.clone()),
    };
    let log = canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            if window.visibility() == gpui::Visibility::Visible {
                log_painted_text(window.window_handle().window_id(), text.clone())
            }
        },
    )
    .keeps_no_position()
    .absolute()
    .unlifted()
    .w(px(0.0))
    .h(px(0.0));
    div().relative().unlifted().child(log).child(styled).into_any_element()
}

/// Selection key for an element. `sub` distinguishes multiple text runs painted
/// by one element, such as the lines of a code block.
pub fn selection_key(element_id: u64, sub: usize) -> Arc<str> {
    format!("{element_id}:{sub}").into()
}

/// Inputs for [`selectable_text`].
/// Where a run's highlight washes come from. Never both: retained text is
/// located once for the whole subtree, while a string generated inside
/// `render()` is matched against itself.
#[derive(Clone)]
pub enum HighlightSource {
    /// Retained text (`#text` nodes). A match can span the several host nodes React makes
    /// for one interpolated line, because they were merged before matching.
    Resolved(Arc<super::search::HighlightContext>),
    /// `<code-block>`, `<markdown>`, `<diff>`: text the retained tree never sees.
    Native(Arc<super::search::HighlightContext>),
}

pub struct SelectableText {
    /// Element that owns the run, and the run's index within it. The selection
    /// key is derived from these, so nothing has to parse it back apart.
    pub element_id: u64,
    pub sub: usize,
    /// Where the owning element sits in the document, see [`selection::DocPos`]. Child indices
    /// from the root through the retained tree, which for a virtual-list row start at the list's.
    pub path: selection::DocPath,
    pub text: SharedString,
    /// `None` is the important case for plain `#text` nodes: gpui then derives
    /// one run from `window.text_style()`, so colour, weight and family keep
    /// inheriting from ancestor `style` props. Pass `Some(..)` only when the
    /// element owns its own colours, as `<code-block>` and `<diff>` do.
    pub runs: Option<Vec<TextRun>>,
    /// Per-run changes laid over the inherited text style, for a paragraph whose
    /// inline boxes restyle parts of it. Empty means plain text; otherwise the
    /// lengths cover `text` exactly. Mutually exclusive with `runs`.
    pub run_styles: Vec<super::paragraph::RunStyle>,
    pub selection: SharedSelection,
    pub wash_color: Hsla,
    /// The bytes washed for the node selection ([`crate::editing::node_selection`]), in `wash_color`
    /// like the painted selection. It lives in the tree and not in `selection`, so a change to it
    /// invalidates the paragraph and not the frame.
    pub node_wash: Vec<Range<usize>>,
    /// The caret of an editing host that is in this paragraph, painted over the wash.
    pub caret: Option<crate::editing::caret::CaretPaint>,
    /// Paints additional quads under the glyphs before the selection wash:
    /// inline-code pills, word-diff highlights. Receives the laid-out text so
    /// it can turn byte ranges into rects with [`range_rects`].
    pub extra_wash: Option<Box<dyn Fn(&TextLayout, &mut Window)>>,
    /// Clickable byte ranges and their payloads, typically link URLs.
    pub links: Vec<(Range<usize>, String)>,
    /// Called with the payload of the range under a click.
    pub on_link: Option<Arc<dyn Fn(&str)>>,
    /// False under `userSelect: "none"`: the text is still painted, logged and
    /// clickable, but it does not join the selection registry.
    pub selectable: bool,
    /// See [`crate::text::selection::RegisteredText::group`]. `None` for a run
    /// that must never merge with its neighbour, which is every custom element.
    pub group: Option<u64>,
    /// See [`crate::text::selection::RegisteredText::line`].
    pub line: Option<Arc<str>>,
    /// See [`crate::text::selection::RegisteredText::cell`].
    pub cell: Option<selection::TableCell>,
    /// See [`crate::text::selection::RegisteredText::holes`].
    pub holes: Arc<[Range<usize>]>,
    pub highlight: Option<HighlightSource>,
    /// The ends of the text whose empty line space `text-box-trim` cuts.
    pub text_box_trim: gpui::TextBoxTrim,
    /// The inline boxes of a paragraph that the pointer can target, registered
    /// under `element_id` as the container.
    pub inline_targets: Option<Arc<super::inline_hit::Targets>>,
    /// The inline elements of a paragraph that have a box of their own. Their
    /// bounds are recorded from the paragraph's paint.
    pub inline_boxes: Vec<super::inline_bounds::InlineBox>,
    /// The bytes of a paragraph whose inline boxes ask for a `cursor`, see
    /// [`super::inline_cursor`].
    pub inline_cursors: Vec<super::inline_cursor::CursorBox>,
    /// The inline boxes of a paragraph whose `appRegion` differs from the one around them, see
    /// [`super::inline_region`].
    pub inline_regions: Vec<super::inline_region::RegionBox>,
    /// The margin, border and padding of the paragraph's inline boxes along the
    /// line, see [`super::inline_insets`].
    pub inline_insets: Option<std::rc::Rc<super::inline_insets::InsetSpec>>,
    /// The room the `inside` marker of a list item takes before the first glyph, which the marker's
    /// element sets when it is laid out, ahead of this text. The marker is no inline box of the
    /// paragraph: it leaves the text, the offsets of a selection and a search as they are.
    pub leading_marker: Option<crate::layout::list_marker_paint::Room>,
    /// The inline boxes of a paragraph that can take focus, in tree order, see
    /// [`super::inline_focus`].
    pub inline_focus: Vec<super::inline_focus::FocusableBox>,
    /// What the inline boxes of a paragraph paint around their text: background
    /// and border behind the glyphs, outline over them, see
    /// [`super::inline_decoration`].
    pub inline_decorations: Vec<super::inline_decoration::BoxDecoration>,
    /// The inline boxes with an `opacity` below one, painted as groups after the rest of the
    /// text, see [`super::paragraph::OpacityGroup`].
    pub opacity_groups: Vec<super::paragraph::OpacityGroup>,
    /// The boxes of a paragraph the line layout aligns to their lines, see
    /// [`super::paragraph::listed_boxes`].
    pub aligned_boxes: Vec<super::paragraph::BoxStyle>,
    /// The atomic inlines of a paragraph. `parent` of each is an index of `aligned_boxes`.
    pub atomics: Vec<gpui::AtomicInline>,
    /// How far past its box the text can draw, if it may be skipped outside its clip, see
    /// [`gpui::InteractiveElement::cullable`].
    pub cull_outset: Option<gpui::Edges<gpui::Pixels>>,
}

impl SelectableText {
    pub fn new(
        element_id: u64,
        sub: usize,
        path: selection::DocPath,
        text: SharedString,
        runs: Option<Vec<TextRun>>,
        selection: SharedSelection,
        wash_color: Hsla,
    ) -> Self {
        Self {
            element_id,
            sub,
            path,
            text,
            runs,
            run_styles: Vec::new(),
            selection,
            wash_color,
            node_wash: Vec::new(),
            caret: None,
            extra_wash: None,
            links: Vec::new(),
            on_link: None,
            selectable: true,
            group: None,
            line: None,
            cell: None,
            holes: Arc::from([]),
            highlight: None,
            text_box_trim: gpui::TextBoxTrim::default(),
            inline_targets: None,
            inline_boxes: Vec::new(),
            inline_cursors: Vec::new(),
            inline_regions: Vec::new(),
            inline_insets: None,
            leading_marker: None,
            inline_focus: Vec::new(),
            inline_decorations: Vec::new(),
            opacity_groups: Vec::new(),
            aligned_boxes: Vec::new(),
            atomics: Vec::new(),
            cull_outset: None,
        }
    }
}

/// The insets a text is laid out with: its boxes' space, and the room of a list marker before the first glyph, with the key
/// the layout caches them by. The marker's room is a function of its kind and text, which the key has, and of the font, which
/// the key of the measure has from the runs.
fn insets_of(
    spec: Option<std::rc::Rc<super::inline_insets::InsetSpec>>,
    marker: Option<crate::layout::list_marker_paint::Room>,
    text_len: usize,
) -> Option<(u64, impl Fn(Option<gpui::Pixels>) -> Vec<gpui::TextInset> + 'static)> {
    if spec.is_none() && marker.is_none() {
        return None;
    }
    let mut hasher = DefaultHasher::new();
    spec.as_ref().map(|spec| spec.text_key()).hash(&mut hasher);
    marker.as_ref().map(|room| room.width_key).hash(&mut hasher);
    let key = hasher.finish();
    Some((key, move |width: Option<gpui::Pixels>| {
        let mut insets = Vec::new();
        if let Some(marker) = &marker {
            insets.push(gpui::TextInset { range: 0..text_len, leading: marker.advance.get(), trailing: gpui::Pixels::ZERO });
        }
        if let Some(spec) = &spec {
            insets.extend(spec.at(width).text());
        }
        insets
    }))
}

/// A selectable text element: `StyledText` with a canvas underlay that paints
/// the selection wash and registers into the frame registry.
pub fn selectable_text(opts: SelectableText) -> gpui::AnyElement {
    let SelectableText {
        element_id,
        sub,
        path,
        text,
        runs,
        run_styles,
        selection,
        wash_color,
        node_wash,
        caret,
        extra_wash,
        links,
        on_link,
        selectable,
        group,
        line,
        cell,
        holes,
        highlight,
        text_box_trim,
        inline_targets,
        inline_boxes,
        inline_cursors,
        inline_regions,
        inline_insets,
        leading_marker,
        inline_focus,
        inline_decorations,
        opacity_groups,
        aligned_boxes,
        atomics,
        cull_outset,
    } = opts;
    let key = selection_key(element_id, sub);
    let doc = selection::DocPos::new(path, sub);

    debug_assert!(
        runs.is_none() || run_styles.is_empty(),
        "a text has either explicit runs or inline run styles"
    );
    let has_atomics = !atomics.is_empty();
    let first_row = leading_marker.as_ref().map(|room| room.first_row.clone());
    let (layout, glyphs) = if run_styles.is_empty() {
        let styled = match runs {
            Some(runs) => StyledText::new(text.clone()).with_runs(runs),
            None => StyledText::new(text.clone()),
        };
        let styled = match insets_of(inline_insets, leading_marker, text.len()) {
            Some((key, insets)) => styled.with_insets_for_width(key, insets),
            None => styled,
        }
        .with_text_box_trim(text_box_trim);
        (styled.layout().clone(), Glyphs::Plain(styled))
    } else {
        let inline = super::paragraph::InlineText::new(text.clone(), run_styles)
            .with_boxes(aligned_boxes, atomics);
        let inline = match insets_of(inline_insets, leading_marker, text.len()) {
            Some((key, insets)) => inline.with_insets_for_width(key, insets),
            None => inline,
        }
        .with_text_box_trim(text_box_trim);
        (inline.layout().clone(), Glyphs::Paragraph(inline))
    };
    super::atomic::note(element_id, &layout);
    // The marker that comes before this text paints where its first row starts, which alignment moves.
    let settled: Option<Box<dyn FnOnce()>> = first_row.map(|first_row| {
        let layout = layout.clone();
        Box::new(move || first_row.set(Some(layout.bounds().origin.x + layout.align_offset_at(0)))) as Box<dyn FnOnce()>
    });

    let behind: Vec<_> = inline_decorations
        .iter()
        .filter(|decoration| decoration.group == 0 && decoration.paint.paints())
        .cloned()
        .collect();
    let rings: Vec<_> = inline_decorations
        .iter()
        .filter(|decoration| decoration.group == 0 && decoration.outline.is_some())
        .cloned()
        .collect();
    let decorations = (!rings.is_empty())
        .then(|| super::inline_decoration::overlay(layout.clone(), rings));
    let groups = (!opacity_groups.is_empty())
        .then(|| opacity_group_pass(layout.clone(), text.clone(), opacity_groups, inline_decorations));
    let cursor_hitboxes = (!inline_cursors.is_empty())
        .then(|| super::inline_cursor::hitboxes(layout.clone(), inline_cursors));
    let region_hitboxes = (!inline_regions.is_empty())
        .then(|| super::inline_region::regions(layout.clone(), inline_regions));
    let press_focus: Vec<_> = inline_focus
        .iter()
        .map(|focusable| (focusable.id, focusable.handle.clone()))
        .collect();
    // The wrapper exists to hold the underlay and what is placed around the glyphs; with none of
    // that the leaf runs the same two closures from one element.
    let alone = decorations.is_none()
        && groups.is_none()
        && cursor_hitboxes.is_none()
        && region_hitboxes.is_none()
        && press_focus.is_empty()
        && !has_atomics
        && caret.is_none();
    // The caret is painted above the glyphs, where a layer of the window shows it and a window that
    // draws it itself does too, as in a browser.
    let caret_above = caret.clone().map(|caret| {
        let layout = layout.clone();
        let mut canvas = canvas(
            |_, _, _| (),
            move |_, _, window, cx: &mut gpui::App| {
                if window.visibility() == gpui::Visibility::Hidden {
                    return;
                }
                if let Some(rect) = caret.locate(&layout, window) {
                    caret.paint(rect, window, cx);
                }
            },
        )
        .keeps_no_position();
        InPlace::new(&mut canvas).absolute().unlifted().size_full();
        canvas
    });
    let announced = highlight.clone().map(|source| (source, key.clone(), doc.clone(), text.clone()));
    let inline_boxes = std::rc::Rc::new(inline_boxes);
    let layout_of_boxes = layout.clone();
    let boxes_to_record = inline_boxes.clone();
    let (prepaint, paint) = (
        move |window: &mut Window| {
            // Numbers the find matches in document order, which needs every run's matches
            // before the first one paints. See `search::wash`.
            if window.visibility() == gpui::Visibility::Hidden {
                return;
            }
            // A pass that lays out and does not paint (a bounds read) records the boxes of the
            // inline elements once every run is prepainted: this canvas comes before the glyphs
            // that finish the paragraph's line layout.
            if window.is_layout_pass() && !boxes_to_record.is_empty() {
                let layout = layout_of_boxes.clone();
                let boxes = boxes_to_record.clone();
                let to_window = window.transform();
                window.publish_layout(move |window, _| {
                    super::inline_bounds::record(&layout, &boxes, to_window, window)
                });
            }
            let Some((source, key, doc, text)) = &announced else {
                return;
            };
            let window_id = window.window_handle().window_id();
            match source {
                HighlightSource::Resolved(ctx) => {
                    super::search::announce_retained_run(window_id, ctx, key, doc)
                }
                HighlightSource::Native(ctx) => {
                    super::search::announce_native_run(window_id, ctx, key, doc, text)
                }
            }
        },
        move |window: &mut Window, cx: &mut gpui::App| {
            // Hidden text is not on screen: it takes no part in selection, links, search washes
            // or the painted-text log.
            if window.visibility() == gpui::Visibility::Hidden {
                return;
            }
            let window_id = window.window_handle().window_id();
            super::inline_decoration::paint_behind(&layout, &behind, window, cx);
            if let Some(paint) = &extra_wash {
                paint(&layout, window);
            }
            // Search washes sit UNDER the selection wash, so a selection over a
            // match still reads as a selection.
            let washes = match &highlight {
                Some(HighlightSource::Resolved(ctx)) => {
                    super::search::washes_for_retained_run(window_id, ctx, &key)
                }
                Some(HighlightSource::Native(ctx)) => {
                    super::search::washes_for_native_run(window_id, ctx, &key, &text)
                }
                None => Vec::new(),
            };
            paint_highlight_washes(&layout, element_id, sub, &text, &washes, window);
            let node_wash = if selectable { node_wash.clone() } else { Vec::new() };
            let ranges = if selectable {
                let mut ranges = selection.lock().wash_ranges(&key);
                ranges.extend(node_wash.iter().cloned());
                ranges
            } else {
                Vec::new()
            };
            for range in ranges {
                let mut rects = range_rects(&layout, &range, 0.0, 0.0);
                super::inline_insets::trim_wash(&layout, &text, &range, &mut rects);
                for rect in rects {
                    window.paint_quad(quad(
                        rect,
                        px(0.0),
                        wash_color,
                        px(0.0),
                        gpui::transparent_black(),
                        BorderStyle::default(),
                    ));
                }
            }
            let painted_caret = caret.as_ref().and_then(|caret| caret.locate(&layout, window));
            if selectable {
                let entry = RegEntry {
                    key: key.clone(),
                    doc: doc.clone(),
                    text: text.clone(),
                    layout: layout.clone(),
                    group,
                    line: line.clone(),
                    cell,
                    holes: holes.clone(),
                    to_window: window.transform(),
                    node_wash,
                    caret: painted_caret,
                };
                crate::tape::write_placed(
                    Kind::Text,
                    (window_id, entry),
                    // Its layout is moved by the frame, with the subtree.
                    |(window, entry)| with_frame(*window, |frame| frame.registry.push(entry.clone())),
                    |(_, entry), _| describe_text(entry, &entry.doc, true, gpui::Point::default()),
                    |(window, entry), root| {
                        let doc = entry.doc.relative_to(root);
                        (window, RegEntry { doc, ..entry })
                    },
                );
            }
            log_painted_text(window_id, text.clone());
            if let Some(targets) = &inline_targets {
                super::inline_hit::register(
                    window_id,
                    element_id,
                    layout.clone(),
                    targets.clone(),
                );
            }
            super::inline_bounds::record(&layout, &inline_boxes, window.transform(), window);
            super::inline_focus::focus_on_press(window, element_id, press_focus.clone());
            if let Some(on_link) = &on_link {
                register_link_listener(window, &layout, &links, on_link, &selection);
            }
        },
    );

    if alone && super::leaf::enabled() {
        return super::leaf::TextLeaf::new(glyphs, prepaint, paint, cull_outset, settled).into_any_element();
    }
    let mut underlay = canvas(move |_, window, _| prepaint(window), move |_, _, window, cx| paint(window, cx))
        .keeps_no_position();
    InPlace::new(&mut underlay).absolute().unlifted().size_full();

    // Positioned only to hold the underlay. Lifted, every text run would rise above the
    // later boxes of its context.
    let mut wrapper = div();
    let wrapper_in_place = InPlace::new(&mut wrapper).relative().unlifted();
    let wrapper_in_place = match cull_outset {
        Some(outset) => wrapper_in_place.cullable(outset),
        None => wrapper_in_place,
    };
    wrapper_in_place
        .child(underlay)
        .child(glyphs.into_any())
        .children(settled.map(settle_after_glyphs))
        .children(caret_above)
        .children(decorations)
        .children(groups)
        .children(cursor_hitboxes)
        .children(region_hitboxes)
        .children(super::inline_focus::anchors(inline_focus));
    wrapper.into_any_element()
}

/// An element of no size that runs `settled` when it is prepainted, which in a text's wrapper is after the glyphs.
fn settle_after_glyphs(settled: Box<dyn FnOnce()>) -> impl IntoElement {
    canvas(move |_, _, _| settled(), |_, _, _, _| {}).keeps_no_position().absolute().unlifted().w(px(0.0)).h(px(0.0))
}

/// Paints every opacity group of a paragraph, after its glyphs and rings: CSS paints a box with
/// an `opacity` below one after the inline content of the stacking context around it.
fn opacity_group_pass(
    layout: TextLayout,
    text: SharedString,
    groups: Vec<super::paragraph::OpacityGroup>,
    decorations: Vec<super::inline_decoration::BoxDecoration>,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, cx| {
            if window.visibility() == gpui::Visibility::Hidden {
                return;
            }
            for root in groups.iter().filter(|group| group.parent == 0) {
                paint_opacity_group(&layout, &text, &groups, &decorations, root, window, cx);
            }
        },
    )
    .absolute()
    .size_full()
}

/// One group: what it paints, composited at its `opacity`, with its own groups inside it, over
/// its glyphs.
fn paint_opacity_group(
    layout: &TextLayout,
    text: &str,
    groups: &[super::paragraph::OpacityGroup],
    decorations: &[super::inline_decoration::BoxDecoration],
    group: &super::paragraph::OpacityGroup,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let effect = gpui::GroupEffect { opacity: group.opacity, ..Default::default() };
    window.with_effect_group(effect, None, |window| {
        let own: Vec<_> = decorations
            .iter()
            .filter(|decoration| decoration.group == group.id)
            .cloned()
            .collect();
        let behind: Vec<_> = own.iter().filter(|decoration| decoration.paint.paints()).cloned().collect();
        super::inline_decoration::paint_behind(layout, &behind, window, cx);
        layout.paint_group(text, group.id, window, cx);
        super::inline_decoration::paint_rings(layout, &own, window, cx);
        for inner in groups.iter().filter(|inner| inner.parent == group.id) {
            paint_opacity_group(layout, text, groups, decorations, inner, window, cx);
        }
    });
}

/// Paint one run's highlight washes and log their geometry.
fn paint_highlight_washes(
    layout: &TextLayout,
    element_id: u64,
    sub: usize,
    text: &SharedString,
    washes: &[super::search::Wash],
    window: &mut Window,
) {
    for wash in washes {
        let mut rects = range_rects(layout, &wash.range, 0.0, 0.0);
        super::inline_insets::trim_wash(layout, text, &wash.range, &mut rects);
        if rects.is_empty() {
            continue;
        }
        for rect in &rects {
            window.paint_quad(quad(
                *rect,
                px(wash.radius),
                wash.color,
                px(0.0),
                gpui::transparent_black(),
                BorderStyle::default(),
            ));
        }
        with_frame(window.window_handle().window_id(), |frame| {
            frame.highlights.push(PaintedHighlight {
                element_id,
                sub,
                text: text.clone(),
                start: utf16_offset(text, wash.range.start),
                end: utf16_offset(text, wash.range.end),
                active: wash.active,
                rects: rects
                    .iter()
                    .map(|r| {
                        (
                            f32::from(r.origin.x),
                            f32::from(r.origin.y),
                            f32::from(r.size.width),
                            f32::from(r.size.height),
                        )
                    })
                    .collect(),
            })
        });
    }
}

/// Fire `on_link` for the range under a click.
///
/// Registered on mouse UP and skipped when a selection exists, so a drag that
/// happens to end on a link selects text instead of navigating. gpui's
/// `InteractiveText` does per-range hit testing too, but it owns the
/// `StyledText` and would displace the selection underlay.
fn register_link_listener(
    window: &mut Window,
    layout: &TextLayout,
    links: &[(Range<usize>, String)],
    on_link: &Arc<dyn Fn(&str)>,
    selection: &SharedSelection,
) {
    use gpui::{DispatchPhase, MouseButton, MouseUpEvent};

    if links.is_empty() {
        return;
    }
    let (layout, links, on_link, selection) = (
        layout.clone(),
        links.to_vec(),
        on_link.clone(),
        selection.clone(),
    );
    window.on_mouse_event(move |e: &MouseUpEvent, phase, _window, _cx| {
        if phase != DispatchPhase::Bubble || e.button != MouseButton::Left {
            return;
        }
        if !layout.bounds().contains(&e.position) {
            return;
        }
        // A drag that ends on a link is a selection, not a navigation. gpui
        // dispatches bubble listeners in reverse registration order, so the
        // spans from the drag's mouse-moves are already resolved here.
        if selection.lock().selected_text().is_some() {
            return;
        }
        // `index_for_position` returns Err with the nearest index when the
        // point is past the end of a line. Only an exact hit counts, otherwise
        // clicking the empty space after a paragraph would open its last link.
        let Ok(ix) = layout.index_for_position(e.position) else {
            return;
        };
        if let Some((_, payload)) = links.iter().find(|(range, _)| range.contains(&ix)) {
            on_link(payload);
        }
    });
}

/// Where a window position lands in the registry.
struct RegistryHit {
    /// The index into the registry, which is in paint order.
    entry: usize,
    /// The byte offset in the entry's text.
    index: usize,
    /// The position in the space of the entry's layout.
    local: gpui::Point<gpui::Pixels>,
    /// How far the position is from the text in the window's pixels, vertical then horizontal: `(0.0, 0.0)`
    /// where a text contains it.
    distance: (f32, f32),
}

/// The text a window position lands in, and the byte offset in it.
///
/// Each text is hit through its own transform: the position is mapped into the space the text is
/// laid out in, as Chrome does for `caretPositionFromPoint`, and a text a transform flattens is
/// not hit. Prefers the text whose full bounds contain the point, taking the LAST such text in
/// paint order so an overlay wins over what it covers. Only when the point is outside every
/// text does it fall back to the nearest by vertical then horizontal distance, measured in the
/// text's own space and scaled to the window's. `index_for_position` then clamps: left of a line
/// is the line start, right of a line is the line end.
///
/// Mouse-down uses [`registry_point_on_line`] so a press in a composer or
/// titlebar does not start a selection on the nearest paragraph. The drag
/// head keeps the unbounded clamp so a selection that already started can
/// still run into the gutter or past the last line.
///
/// Comet compares Y only, because its transcript is a single column where two
/// texts never share a vertical band. GPUIX lays out arbitrary React trees: a
/// Y-only match picks the leftmost text in a flex row no matter where the
/// pointer actually is.
fn registry_point(
    window: WindowId,
    position: gpui::Point<gpui::Pixels>,
) -> Option<RegistryHit> {
    registry_point_among(window, position, &|_| true)
}

/// [`registry_point`] over the texts `allow` lets through. `allow` runs while the frame is borrowed,
/// so it must not read the painted frame.
fn registry_point_among(
    window: WindowId,
    position: gpui::Point<gpui::Pixels>,
    allow: &dyn Fn(&RegEntry) -> bool,
) -> Option<RegistryHit> {
    with_frame(window, |frame| {
        let reg = frame.registry();
        let mut contained: Option<(usize, gpui::Point<gpui::Pixels>)> = None;
        let mut nearest: Option<(usize, gpui::Point<gpui::Pixels>, (f32, f32))> = None;

        for (ei, entry) in reg.iter().enumerate() {
            if !allow(entry) {
                continue;
            }
            let Some(local) = entry.local(position) else {
                continue;
            };
            let b = entry.layout.bounds();
            if b.contains(&local) {
                contained = Some((ei, local));
                continue;
            }
            let scale = entry.scale();
            let dy = if local.y < b.top() {
                f32::from(b.top() - local.y)
            } else if local.y > b.bottom() {
                f32::from(local.y - b.bottom())
            } else {
                0.0
            };
            // Within a shared band, break the tie on horizontal distance so a
            // drag in the right-hand column does not snap to the left one.
            // Compared lexicographically: vertical distance dominates outright,
            // because a weighted sum lets a huge dx beat a 1px dy.
            let dx = if local.x < b.left() {
                f32::from(b.left() - local.x)
            } else if local.x > b.right() {
                f32::from(local.x - b.right())
            } else {
                0.0
            };
            let distance = (dy * scale, dx * scale);
            if nearest.is_none_or(|(_, _, best): (usize, _, (f32, f32))| distance < best) {
                nearest = Some((ei, local, distance));
            }
        }

        let ((ei, local), distance) = match contained {
            Some(hit) => (hit, (0.0, 0.0)),
            None => nearest.map(|(ei, local, distance)| ((ei, local), distance))?,
        };
        let index = match reg[ei].layout.index_for_position(local) {
            Ok(ix) | Err(ix) => ix,
        };
        Some(RegistryHit { entry: ei, index, local, distance })
    })
}

/// The text of the last painted frame that `key` names (`selection_key`), if it painted.
pub(crate) fn painted_text_by_key(window: WindowId, key: &str) -> Option<RegEntry> {
    with_frame(window, |frame| frame.registry().iter().find(|entry| &*entry.key == key).cloned())
}

/// Every text of the last painted frame, in document order.
pub(crate) fn painted_texts_in_document_order(window: WindowId) -> Vec<RegEntry> {
    with_frame(window, |frame| {
        let entries = frame.registry();
        let docs: Vec<&selection::DocPos> = entries.iter().map(|entry| &entry.doc).collect();
        selection::document_order(&docs).into_iter().map(|ix| entries[ix].clone()).collect()
    })
}

/// The text a window position lands in, as [`registry_point`] finds it among the texts `allow` lets
/// through (which must not read the painted frame), with the position in the space of its layout and how
/// far from the text it is (vertical, then horizontal, in the window's pixels).
pub(crate) fn painted_text_at_among(
    window: WindowId,
    position: gpui::Point<gpui::Pixels>,
    allow: &dyn Fn(&RegEntry) -> bool,
) -> Option<(RegEntry, gpui::Point<gpui::Pixels>, (f32, f32))> {
    let hit = registry_point_among(window, position, allow)?;
    with_frame(window, |frame| frame.registry().get(hit.entry).cloned()).map(|entry| (entry, hit.local, hit.distance))
}

/// Like [`registry_point`], but only when the pointer shares a text's vertical
/// band. That is the empty start or end of the line, a gutter, or parent
/// padding on that row. A press above or below every line is chrome.
fn registry_point_on_line(
    window: WindowId,
    position: gpui::Point<gpui::Pixels>,
) -> Option<RegistryHit> {
    let hit = registry_point(window, position)?;
    with_frame(window, |frame| {
        let b = frame.registry().get(hit.entry)?.layout.bounds();
        (hit.local.y >= b.top() && hit.local.y <= b.bottom()).then_some(hit)
    })
}

/// Resolve the drag head, an index into the registry's paint order, into spans in document
/// order.
fn resolve_drag(window: WindowId, selection: &SharedSelection, head: (usize, usize)) -> bool {
    with_frame(window, |frame| {
        let painted: Vec<(selection::RegisteredText, &selection::DocPos)> = frame
            .registry()
            .iter()
            .map(|e| {
                let text = selection::RegisteredText {
                    line: e.line.as_deref(),
                    cell: e.cell,
                    holes: &e.holes,
                    ..selection::RegisteredText::whole(e.key.as_ref(), e.text.as_ref(), e.group)
                };
                (text, &e.doc)
            })
            .collect();
        selection.lock().update_drag_painted(&painted, head)
    })
}

/// Continue an active drag at a window position.
pub(crate) fn update_drag_at(
    window: WindowId,
    selection: &SharedSelection,
    position: gpui::Point<gpui::Pixels>,
) -> bool {
    let Some(head) = registry_point(window, position) else {
        return false;
    };
    resolve_drag(window, selection, (head.entry, head.index))
}

/// One window-level mouse-down for the whole frame.
///
/// Per-element downs required the press to land inside a `TextLayout` box,
/// which is the glyph bounds, not the parent padding. A single listener
/// clamps with [`registry_point_on_line`].
fn register_down_listener(window: &mut Window, selection: &SharedSelection) {
    use gpui::{DispatchPhase, MouseButton, MouseDownEvent};

    let selection = selection.clone();
    window.on_mouse_event(move |e: &MouseDownEvent, phase, window, _cx| {
        if phase != DispatchPhase::Bubble || e.button != MouseButton::Left {
            return;
        }
        // As in the DOM, a prevented mousedown starts no selection.
        if window.default_prevented() {
            return;
        }
        let window_id = window.window_handle().window_id();
        if start_region_at(window_id, e.position) == Some(false) {
            let mut sel = selection.lock();
            if !sel.is_active() {
                return;
            }
            sel.clear();
            drop(sel);
            window.refresh();
            return;
        }
        let hit = registry_point_on_line(window_id, e.position).and_then(|hit| {
            with_frame(window_id, |frame| {
                frame
                    .registry()
                    .get(hit.entry)
                    .map(|entry| (entry.key.clone(), entry.text.clone(), hit.index))
            })
        });
        let mut sel = selection.lock();
        let was_active = sel.is_active();
        if let Some((key, text, ix)) = hit {
            match e.click_count {
                2 => {
                    window.blur();
                    let range = selection::word_range(&text, ix);
                    sel.begin_with_span(&key, &text, range);
                }
                n if n >= 3 => {
                    window.blur();
                    sel.begin_with_span(&key, &text, 0..text.len());
                }
                // A tap must not select or blur. iOS uses that gesture to
                // scroll or to focus an input; the first dragging move
                // promotes this press into a real selection.
                _ => sel.arm(&key, ix),
            }
        } else if sel.is_active() || sel.is_pending() {
            sel.clear();
        } else {
            return;
        }
        let needs_refresh = was_active || sel.is_active();
        drop(sel);
        if needs_refresh {
            window.refresh();
        }
    });
}

/// One window-level move and up listener for the frame.
///
/// These are independent of the anchor run, so virtualization cannot remove
/// the listener that owns the active drag. The reset canvas is the first root
/// child, so gpui's reverse bubble order runs these last. Do not stop
/// propagation on mouse-up elsewhere, or a drag and its edge-scroll timer
/// stay armed.
fn register_drag_listeners(
    window: &mut Window,
    selection: &SharedSelection,
    editing: crate::editing::pointer::EditingPointer,
    on_drag_move: impl Fn(WindowId, gpui::Point<gpui::Pixels>, &mut gpui::App) + 'static,
    on_drag_end: impl Fn(&mut gpui::App) + 'static,
) {
    use gpui::{DispatchPhase, MouseButton, MouseMoveEvent, MouseUpEvent};

    let move_selection = selection.clone();
    let move_editing = editing.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        // A drag that began in an editing host is the host's: it never reaches the painted selection.
        if phase == DispatchPhase::Bubble && move_editing.moved(event, window, cx) {
            return;
        }
        if phase != DispatchPhase::Bubble || !event.dragging() {
            return;
        }
        if move_selection.lock().promote_pending() {
            window.blur();
        }
        let window_id = window.window_handle().window_id();
        if update_drag_at(window_id, &move_selection, event.position) {
            window.refresh();
        }
        if move_selection.lock().is_dragging() {
            on_drag_move(window_id, event.position, cx);
        }
    });

    let up_selection = selection.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
            return;
        }
        if editing.released(window, cx) {
            return;
        }
        let mut selection = up_selection.lock();
        let was_dragging = selection.is_dragging();
        selection.cancel_pending();
        selection.end_active_drag();
        drop(selection);
        // A tap never started a drag. Calling on_drag_end anyway nested-updates
        // GpuixView while GPUI still holds the root lease for this mouse-up.
        if was_dragging {
            on_drag_end(cx);
        }
    });
}

/// The wash boxes for one byte range: one box per visual line the range covers,
/// since soft wraps split it, in window coordinates from the laid-out text's own
/// geometry.
///
/// `pad_x` overhangs the box horizontally (inline code); `inset_y` shrinks it
/// vertically. Both are 0 for a selection wash, which wants full-height boxes
/// that tile seamlessly across wrapped rows, however tall each row is.
pub fn range_rects(
    layout: &TextLayout,
    range: &Range<usize>,
    pad_x: f32,
    inset_y: f32,
) -> Vec<Bounds<gpui::Pixels>> {
    range_rows_with_positions(
        layout.bounds(),
        range,
        false,
        pad_x,
        inset_y,
        |index| position_on_row(layout, index),
        |index| layout.row_for_index(index),
        |index| layout.align_offset_at(index),
        |_| px(0.0),
    )
    .into_iter()
    .map(|row| row.rect)
    .collect()
}

/// Where the byte `index` is along its row, and the top of the row. gpui puts the placeholder
/// of an atomic inline at the top of the margin box of the box, which is not on the top of the
/// row, and a range along a row is measured from the row.
fn position_on_row(layout: &TextLayout, index: usize) -> Option<gpui::Point<gpui::Pixels>> {
    let position = layout.position_for_index(index)?;
    let row = layout.row_for_index(index)?;
    Some(point(position.x, row.top))
}

/// A visual line a byte range covers.
pub struct RangeRow {
    /// The part of the range on the row, the full height of the row.
    pub rect: Bounds<gpui::Pixels>,
    /// The byte the part starts at, which is where its line's metrics are found.
    pub start: usize,
    /// The byte the part ends at. The glyph at `end` is on the next row when this one is
    /// followed by another: a wrap boundary is the end of the row above for an index, and the
    /// start of the row below for a glyph.
    pub end: usize,
    /// The row the part is on.
    pub row: TextRow,
}

/// [`range_rects`] without padding, and with the row each box is on. A row that ends in a
/// soft hyphen of the range is as wide as the hyphen Chrome draws there too: the box of an
/// element holds it, where the wash over a selection does not. `keep_empty` keeps a range of a glyph
/// of no width as a rect of no width.
pub fn range_rows(layout: &TextLayout, range: &Range<usize>, keep_empty: bool) -> Vec<RangeRow> {
    range_rows_with_positions(
        layout.bounds(),
        range,
        keep_empty,
        0.0,
        0.0,
        |index| position_on_row(layout, index),
        |index| layout.row_for_index(index),
        |index| layout.align_offset_at(index),
        |index| layout.hyphen_width_at_break(index),
    )
}

/// `align_offset` is how far text alignment moves the row a byte is on from the left of `bounds`,
/// and `hyphen_after` how wide the hyphen is that a row ending at a byte has, which the part of
/// the range on the row holds when it reaches the end of the row.
fn range_rows_with_positions(
    bounds: Bounds<gpui::Pixels>,
    range: &Range<usize>,
    keep_empty: bool,
    pad_x: f32,
    inset_y: f32,
    position_for_index: impl Fn(usize) -> Option<gpui::Point<gpui::Pixels>>,
    row_for_index: impl Fn(usize) -> Option<TextRow>,
    align_offset: impl Fn(usize) -> gpui::Pixels,
    hyphen_after: impl Fn(usize) -> gpui::Pixels,
) -> Vec<RangeRow> {
    let mut rects = Vec::new();
    let mut cur = range.start;
    // Walk the range one visual row at a time: binary search for the furthest
    // index that still sits on the current row.
    let mut guard = 0;
    while cur < range.end && guard < 256 {
        guard += 1;
        let Some(mut p1) = position_for_index(cur) else {
            break;
        };
        let mut row_index = cur;
        if let Some(after) = position_for_index(cur.saturating_add(1)) {
            if after.y > p1.y {
                p1 = point(bounds.left() + align_offset(cur + 1), after.y);
                row_index = cur + 1;
            }
        }
        // A soft-wrap boundary closes one row with upstream affinity and starts
        // the next row with the downstream correction above.
        let (seg_end, next) = match position_for_index(range.end) {
            Some(pe) if pe.y == p1.y => (range.end, range.end),
            _ => {
                let (mut lo, mut hi) = (cur, range.end);
                while hi - lo > 1 {
                    let mid = lo + (hi - lo) / 2;
                    match position_for_index(mid) {
                        Some(pm) if pm.y == p1.y => lo = mid,
                        _ => hi = mid,
                    }
                }
                (lo, lo)
            }
        };
        if let Some(p2) = position_for_index(seg_end) {
            // A range that holds a glyph and no width, such as the placeholder of an empty box whose
            // padding is a percentage of nothing, has a fragment of no width if the caller asks. A
            // selection has none.
            if p2.x > p1.x || (keep_empty && p2.x == p1.x) {
                let row = row_for_index(row_index)
                    .expect("an index with a position is on a row");
                rects.push(RangeRow {
                    rect: Bounds::new(
                        point(p1.x - px(pad_x), p1.y + px(inset_y)),
                        size(
                            p2.x - p1.x + hyphen_after(seg_end) + px(2.0 * pad_x),
                            row.height - px(2.0 * inset_y),
                        ),
                    ),
                    start: cur,
                    end: seg_end,
                    row,
                });
            }
        }
        if next <= cur {
            break;
        }
        cur = next;
    }
    rects
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Model GPUI's upstream affinity at a soft-wrap boundary: byte 5 is
    /// reported at the end of row 0, while byte 6 is after the first glyph on
    /// row 1.
    fn wrapped_position(ix: usize) -> Option<gpui::Point<gpui::Pixels>> {
        (ix <= 9).then(|| {
            if ix <= 5 {
                point(px(ix as f32 * 10.0), px(0.0))
            } else {
                point(px((ix - 5) as f32 * 10.0), px(22.0))
            }
        })
    }

    fn row_of_height(y: f32, height: f32) -> TextRow {
        TextRow {
            top: px(y),
            height: px(height),
            baseline: px(y + height * 0.75),
        }
    }

    /// Rows 22px tall, like the wrapped text of `wrapped_position`.
    fn even_row(ix: usize) -> Option<TextRow> {
        (ix <= 9).then(|| row_of_height(if ix <= 5 { 0.0 } else { 22.0 }, 22.0))
    }

    fn wrapped_range_rows(range: Range<usize>) -> Vec<RangeRow> {
        range_rows_with_positions(
            Bounds::new(point(px(0.0), px(0.0)), size(px(50.0), px(44.0))),
            &range,
            false,
            0.0,
            0.0,
            wrapped_position,
            even_row,
            |_| px(0.0),
            |_| px(0.0),
        )
    }

    fn wrapped_range_rects(range: Range<usize>) -> Vec<Bounds<gpui::Pixels>> {
        wrapped_range_rows(range).into_iter().map(|row| row.rect).collect()
    }

    #[test]
    fn range_starting_at_soft_wrap_includes_first_glyph() {
        let rects = wrapped_range_rects(5..9);
        assert_eq!(rects.len(), 1);
        assert_eq!(rects[0].origin, point(px(0.0), px(22.0)));
        assert_eq!(rects[0].size, size(px(40.0), px(22.0)));
    }

    #[test]
    fn a_row_names_the_bytes_it_starts_and_ends_at() {
        let rows = wrapped_range_rows(2..9);
        assert_eq!(rows.iter().map(|row| row.start).collect::<Vec<_>>(), vec![2, 5]);
        assert_eq!(rows.iter().map(|row| row.end).collect::<Vec<_>>(), vec![5, 9]);
    }

    #[test]
    fn range_crossing_soft_wrap_includes_first_continuation_glyph() {
        let rects = wrapped_range_rects(2..9);
        assert_eq!(rects.len(), 2);
        assert_eq!(rects[0].origin, point(px(20.0), px(0.0)));
        assert_eq!(rects[0].size, size(px(30.0), px(22.0)));
        assert_eq!(rects[1].origin, point(px(0.0), px(22.0)));
        assert_eq!(rects[1].size, size(px(40.0), px(22.0)));
    }

    /// The first row of `wrapped_position` is 30px tall and the second 50px.
    fn uneven_row(ix: usize) -> Option<TextRow> {
        (ix <= 9).then(|| {
            if ix <= 5 {
                row_of_height(0.0, 30.0)
            } else {
                row_of_height(30.0, 50.0)
            }
        })
    }

    fn uneven_positions(ix: usize) -> Option<gpui::Point<gpui::Pixels>> {
        wrapped_position(ix).map(|position| {
            if position.y > px(0.0) {
                point(position.x, px(30.0))
            } else {
                position
            }
        })
    }

    #[test]
    fn a_row_that_ends_where_the_text_breaks_at_a_soft_hyphen_holds_its_hyphen() {
        let rows = range_rows_with_positions(
            Bounds::new(point(px(0.0), px(0.0)), size(px(50.0), px(44.0))),
            &(2..9),
            false,
            0.0,
            0.0,
            wrapped_position,
            even_row,
            |_| px(0.0),
            |index| if index == 5 { px(4.0) } else { px(0.0) },
        );
        // Byte 2 to the break at 5 is 30 wide, and the hyphen after it 4; the last row has none.
        assert_eq!(rows[0].rect.size.width, px(34.0));
        assert_eq!(rows[1].rect.size.width, px(40.0));
    }

    #[test]
    fn each_box_is_as_tall_as_its_own_row() {
        let rows = range_rows_with_positions(
            Bounds::new(point(px(0.0), px(0.0)), size(px(50.0), px(80.0))),
            &(2..9),
            false,
            0.0,
            0.0,
            uneven_positions,
            uneven_row,
            |_| px(0.0),
            |_| px(0.0),
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].rect.origin, point(px(20.0), px(0.0)));
        assert_eq!(rows[0].rect.size.height, px(30.0));
        assert_eq!(rows[1].rect.origin, point(px(0.0), px(30.0)));
        assert_eq!(rows[1].rect.size.height, px(50.0));
        assert_eq!(rows[0].row, row_of_height(0.0, 30.0));
        assert_eq!(rows[1].row, row_of_height(30.0, 50.0));
    }

    #[test]
    fn an_inset_shrinks_a_tall_row_by_the_same_amount() {
        let rows = range_rows_with_positions(
            Bounds::new(point(px(0.0), px(0.0)), size(px(50.0), px(80.0))),
            &(2..9),
            false,
            0.0,
            1.5,
            uneven_positions,
            uneven_row,
            |_| px(0.0),
            |_| px(0.0),
        );
        assert_eq!(rows[0].rect.size.height, px(27.0));
        assert_eq!(rows[1].rect.origin.y, px(31.5));
        assert_eq!(rows[1].rect.size.height, px(47.0));
    }

    fn paint_into(window: WindowId, label: &str) {
        let text = SharedString::from(label.to_owned());
        with_frame(window, |frame| {
            frame.registry.push(RegEntry {
                key: selection_key(1, 0),
                doc: selection::DocPos::new(Arc::from([]), 0),
                text: text.clone(),
                layout: TextLayout::default(),
                group: None,
                line: None,
                cell: None,
                holes: Arc::from([]),
                to_window: TransformationMatrix::unit(),
                node_wash: Vec::new(),
                caret: None,
            });
            frame.highlights.push(PaintedHighlight {
                element_id: 1,
                sub: 0,
                text: text.clone(),
                start: 0,
                end: 1,
                active: false,
                rects: Vec::new(),
            });
        });
        record_start_region(
            window,
            1,
            Bounds::new(point(px(0.0), px(0.0)), size(px(10.0), px(10.0))),
            false,
            TransformationMatrix::unit(),
        );
        log_painted_text(window, text);
    }

    #[test]
    fn a_window_resetting_its_frame_leaves_another_windows_text_alone() {
        let (one, two) = (WindowId::from(1), WindowId::from(2));
        frame_reset(one);
        frame_reset(two);
        paint_into(one, "one");
        paint_into(two, "two");

        frame_reset(two);

        assert_eq!(painted_text(one), ["one"]);
        assert_eq!(painted_highlights(one).len(), 1);
        assert_eq!(start_region_at(one, point(px(5.0), px(5.0))), Some(false));
        assert_eq!(with_frame(one, |frame| frame.registry().len()), 1);

        assert!(painted_text(two).is_empty());
        assert!(painted_highlights(two).is_empty());
        assert_eq!(start_region_at(two, point(px(5.0), px(5.0))), None);
        assert_eq!(with_frame(two, |frame| frame.registry().len()), 0);
    }
}
