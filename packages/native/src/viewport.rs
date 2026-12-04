//! The viewport: `<html>` is its scroller and its canvas, and `<body>` hands it overflow and
//! background, as CSS Overflow 3 and CSS Backgrounds 3 say.
//!
//! The viewport is the window, and `<html>` is the one box that is as big as it, so `<html>` is the
//! element that scrolls the document (`scroll::apply_container`, as for any scroller). What decides
//! whether and how it scrolls is not its own `overflow` alone: when that is `visible` the viewport
//! takes `<body>`'s (a page that locks scrolling writes `body { overflow: hidden }`), `visible`
//! becoming `auto` and `clip` becoming `hidden`, and the element the value came from is left
//! `visible`. The canvas is painted the same way: an `<html>` with no background of its own
//! paints the one of `<body>`, and `<body>` paints none.
//!
//! These are *used* values. `getComputedStyle` still answers with the declared ones, so the rules
//! are applied to the style a build paints with ([`used_style`]) and to what a walk reads when
//! there is no build to read it from ([`declared_axes`]), never to the style the tree holds.
//!
//! `<html>` is built first and decides from the style it is built with (animations, pointer states and `var()`
//! resolved) and from the overflow `<body>` computes to ([`body_overflow`]: the way `getComputedStyle` resolves a style,
//! without its motion). It records what it decided, and `<body>`, built inside it, builds from that. A change of
//! either rebuilds the other (`RetainedTree::settle_style_change`, `assign_style`, and [`entry_word`] for a decision
//! that no change of a style says, like a transition of the root's background ending), and a pointer state of either is
//! never a patch's (`dispatcher::restyle`), nor is a `<body>` that paints the canvas a unit (`Retain::paints_for_parent`),
//! because a patch repaints one element and the canvas is painted by the other.

use std::sync::Arc;

use crate::css::custom_properties::CustomProperties;
use crate::renderer::BuildCtx;
use crate::retained_tree::{RetainedElement, RetainedTree};
use crate::scroll::{Axes, Overflow};
use crate::style::{Fill, StyleDesc};
use crate::style_memo::StyleMemo;

/// Which of the two elements an element is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    /// The window's root `<html>`.
    Root,
    /// The first `<body>` child of the root, if it has a box.
    Body,
}

/// The root stacking context of the document: an anonymous box as big as the window around the element of `<html>`, so that
/// `<html>` forms a context only when its own style makes one, as any element does. gpui holds a scroller that is a stacking
/// context as one that reorders its children (`NotRelocatable.layered`), and a document that scrolls is that one. It is no host:
/// it has no id, no hitbox and no accessibility node, and it is as large as the `<html>` box, which fills the window.
///
/// It paints the canvas (`paint_canvas`), as CSS paints it under the root stacking context: a descendant with a negative
/// `z-index` is above it, and `<html>` paints only its own box. The layers follow the offset of `scroll`, the scroll handle of `<html>`,
/// as it is when the frame is built.
pub(crate) fn root_context(root: gpui::AnyElement, tree: &RetainedTree, scroll: Option<&gpui::ScrollHandle>) -> gpui::AnyElement {
    use gpui::prelude::*;
    let mut context = gpui::div().size_full().stacking_context();
    let resolved = tree.resolved.borrow();
    let painted = &resolved.canvas().painted;
    if let Some(color) = painted.color.clone() {
        context = context.bg(color);
    }
    if !painted.layers.is_empty() {
        let offset = scroll.map_or_else(gpui::Point::default, |handle| crate::scroll::clamp_offset(handle.offset(), handle.max_offset()));
        context.style().background_layers = Some(painted.layers.iter().cloned().map(|layer| scrolled(layer, -offset.x, -offset.y)).collect());
    }
    context.child(root).into_any_element()
}

/// Whether an element built as a root of a stacking context (`stacking_root`, which the frame sets for the element it starts at, and
/// the anchors and rows set for theirs) is one for what is below it. `<html>` is the element the frame starts at, and its context is
/// the box around it (`root_context`), so it forms one only as its own style does; retention and the build both read this, so
/// that what retention records of `<html>` is what gpui builds.
pub(crate) fn roots_context(tree: &RetainedTree, element: &RetainedElement, stacking_root: bool) -> bool {
    stacking_root && role_of(tree, element) != Some(Role::Root)
}

/// The `Scroller` the element gives what it holds, if it is a scroller whose content can move (`Scroller::of`). The document is
/// declared to scroll (`<html>` is `auto` whatever its content) and has the window for a box before its first layout: unlike a `div`
/// scroller's content, what it holds is not recorded to be moved before it is known to overflow, or a page that never scrolls keeps
/// recordings made for a scroller it never was. Retention is told whether the document has one (`note_document_scroller`).
pub(crate) fn scroller(
    ctx: &mut BuildCtx,
    element: &RetainedElement,
    handle: &gpui::ScrollHandle,
    window: &gpui::Window,
    declared: gpui::Point<bool>,
) -> Option<crate::retain::Scroller> {
    let document = role_of(ctx.tree, element) == Some(Role::Root);
    let scroller = crate::retain::Scroller::of(handle, window.window_handle().window_id(), window.viewport_size(), declared)
        .filter(|_| !document || handle.padding_box().size.width > gpui::px(0.0));
    if document {
        ctx.retain.note_document_scroller(scroller.is_some());
    }
    scroller
}

pub(crate) const VISIBLE: Axes = Axes { x: Overflow::Visible, y: Overflow::Visible };

/// What the root decides in its build and the body, built inside it, builds from; and the styles the two are painted
/// with, which are the declared ones with a rewrite that does not change from build to build.
pub(crate) struct Canvas {
    /// The root has no fill of its own as built, so it paints the one of the body.
    pub from_body: bool,
    /// The fill the body was last built with, for the root to paint once its children are built.
    pub fill: Option<Fill>,
    /// What the root context paints as the canvas, taken from the root (or the body) as it was last built.
    pub painted: Painted,
    /// The canvas has layers (gradients, images): they are positioned by the offset of the document, so a wheel step is
    /// not a move of what was painted (`on_translated` declines it).
    pub has_layers: bool,
    /// The overflow the root computes to, before the body gives its own.
    root: Axes,
    rewrites: StyleMemo<Arc<StyleDesc>>,
}

/// The fill of the canvas: its colour and its layers as they are with the document at its start.
#[derive(Default)]
pub(crate) struct Painted {
    pub color: Option<gpui::Fill>,
    pub layers: Vec<gpui::BackgroundLayer>,
}

impl Default for Canvas {
    fn default() -> Self {
        Self { from_body: false, fill: None, painted: Painted::default(), has_layers: false, root: VISIBLE, rewrites: StyleMemo::default() }
    }
}

/// The role of `element` in the viewport, if it has one.
pub(crate) fn role_of(tree: &RetainedTree, element: &RetainedElement) -> Option<Role> {
    match element.element_type.as_str() {
        "html" if tree.root_id == Some(element.id) => Some(Role::Root),
        "body" if body_of(tree).is_some_and(|body| body.id == element.id) => Some(Role::Body),
        _ => None,
    }
}

/// The element the root takes its overflow and background from: its first `<body>` child, unless
/// that has no box.
pub(crate) fn body_of(tree: &RetainedTree) -> Option<&RetainedElement> {
    let root = tree.elements.get(&tree.root_id?)?;
    if root.element_type != "html" {
        return None;
    }
    root.children
        .iter()
        .filter_map(|id| tree.elements.get(id))
        .find(|child| child.element_type == "body")
        .filter(|body| !crate::layout::box_generation::is_display_none(body))
}

/// Whether `id` is `<html>` or the `<body>` it works with: a change of its style or pointer state
/// is also one of the canvas and of the scroller.
pub(crate) fn takes_part(tree: &RetainedTree, id: u64) -> bool {
    tree.elements.get(&id).is_some_and(|element| role_of(tree, element).is_some())
}

/// The `<body>` that has to be built again after the style of `id` changed, if `id` is `<html>`: it
/// reads what the root declares, and a retained build of it would not see the change.
pub(crate) fn body_that_reads(tree: &RetainedTree, id: u64) -> Option<u64> {
    let element = tree.elements.get(&id)?;
    (role_of(tree, element) == Some(Role::Root)).then(|| body_of(tree)).flatten().map(|body| body.id)
}

/// What the entry key of `element` has to say of what the viewport decided, if it is the body: the root decides in its
/// build, and a body that a frame replays has the decision of the frame it was built in. The root's fill and overflow
/// can change with nothing in the body's subtree, or in a style of the root that was declared, changing (a transition of
/// the root's background that ends, a hover of the root).
pub(crate) fn entry_word(tree: &RetainedTree, element: &RetainedElement) -> Option<u64> {
    if role_of(tree, element) != Some(Role::Body) {
        return None;
    }
    let resolved = tree.resolved.borrow();
    let canvas = resolved.canvas();
    // In the high bits, which the sizes of a container that the word is mixed with do not reach.
    Some((1 + (u64::from(canvas.from_body) | (axes_code(canvas.root) as u64) << 1)) << 48)
}

fn used_axis(overflow: Overflow) -> Overflow {
    match overflow {
        Overflow::Visible => Overflow::Auto,
        Overflow::Clip => Overflow::Hidden,
        other => other,
    }
}

/// The used overflow of the root and of the body, from their computed ones (`body` is `None` when
/// there is none to take it from). The root's is the viewport's: its own unless that is `visible`
/// on both axes and a body can give one, with `visible` becoming `auto` and `clip` `hidden`. The
/// body's is `visible` when it gave its value up, else its own.
pub(crate) fn used_overflow(root: Axes, body: Option<Axes>) -> (Axes, Option<Axes>) {
    let propagates = body.is_some() && root == VISIBLE;
    let source = match body {
        Some(body) if propagates => body,
        _ => root,
    };
    let viewport = Axes { x: used_axis(source.x), y: used_axis(source.y) };
    (viewport, body.map(|own| if propagates { VISIBLE } else { own }))
}

/// Whether a fill paints nothing: the root has no background of its own, so the canvas is the body's.
fn is_transparent(fill: &Fill) -> bool {
    fill.layers.is_empty() && fill.color.as_ref().is_none_or(gpui::Background::is_transparent)
}

fn set_overflow(style: &mut StyleDesc, axes: Axes) {
    let name = |overflow: Overflow| (overflow != Overflow::Visible).then(|| crate::css::computed_style::overflow_name(overflow).to_owned());
    style.overflow = None;
    style.overflow_x = name(axes.x);
    style.overflow_y = name(axes.y);
}

fn clear_background(style: &mut StyleDesc) {
    style.background = None;
    style.background_color = None;
    style.background_image = None;
    style.background_size = None;
    style.background_position = None;
    style.background_repeat = None;
    style.background_origin = None;
    style.background_clip = None;
    style.keeps_background = false;
}

fn has_background(style: &StyleDesc) -> bool {
    style.background.is_some() || style.background_color.is_some() || style.background_image.is_some() || style.keeps_background_quad()
}

fn overflow_code(overflow: Overflow) -> usize {
    match overflow {
        Overflow::Visible => 0,
        Overflow::Clip => 1,
        Overflow::Hidden => 2,
        Overflow::Scroll => 3,
        Overflow::Auto => 4,
    }
}

fn axes_code(axes: Axes) -> usize {
    overflow_code(axes.x) * 5 + overflow_code(axes.y)
}

/// `style` with the overflow `axes` (if any) and without its background if `clears_background`. A style that is the
/// one the element declared is rewritten once and kept (`StyleMemo`): nearly every build of the root is one, and so is a
/// body with a background, and a clone of a `StyleDesc` is thousands of bytes (and counted, `perf_counters`).
fn rewritten(tree: &RetainedTree, element: &RetainedElement, style: Option<&StyleDesc>, axes: Option<Axes>, clears_background: bool) -> Arc<StyleDesc> {
    let rewrite = |source: &StyleDesc| {
        let mut used = source.clone();
        if let Some(axes) = axes {
            set_overflow(&mut used, axes);
        }
        if clears_background {
            clear_background(&mut used);
        }
        Arc::new(used)
    };
    let declared = element.style.as_ref().filter(|declared| style.is_some_and(|style| std::ptr::eq(Arc::as_ptr(declared), style)));
    let Some(declared) = declared else {
        return rewrite(style.unwrap_or(&StyleDesc::default()));
    };
    // The axes and whether the background goes are what makes one answer of another for the same style.
    let tag = (axes.map_or(0, |axes| axes_code(axes) + 1) << 1) | usize::from(clears_background);
    tree.resolved.borrow_mut().canvas_mut().rewrites.of_one_tagged(declared, tag, rewrite)
}

/// The overflow the body computes to, for the root to decide from, as `getComputedStyle` resolves it
/// (`computed_style::resolve_declared`): its `@container` blocks, pointer states, `var()` and focus variants, below
/// the root as it is built. `ctx.inherited` is the root's parent's.
fn body_overflow(ctx: &mut BuildCtx, root: &RetainedElement, root_style: Option<&StyleDesc>, root_custom: &CustomProperties, body: &RetainedElement) -> Axes {
    let Some(declared) = body.style.as_deref() else {
        return VISIBLE;
    };
    let states = crate::css::var_substitution::state_blocks(declared).iter().any(|(_, block)| block.is_some());
    if !states && !declared.reads_containers() && !declared.holds_var_declarations() {
        return Axes::of(declared);
    }
    // The root is the one query container a body can be in, and the build has not made it one for its children yet.
    let mut inside = ctx.inherited.clone();
    inside.self_container = crate::layout::container::query_container(ctx.containers, &ctx.inherited, root, root_style);
    let below_root = inside.descend_with_custom(root_style, root.has_inert_prop(), root_custom.clone());
    let outside = std::mem::replace(&mut ctx.inherited, below_root);
    let folded = crate::layout::container::fold(declared, &ctx.inherited.chain());
    let axes = crate::css::computed_style::resolve_declared(ctx, body, Some(folded.as_ref().unwrap_or(declared)), |style, _| style.map_or(VISIBLE, Axes::of));
    ctx.inherited = outside;
    axes
}

/// The style the root or the body is painted with, if it is not `style`, the one the build
/// resolved. `own_custom` is the custom properties the element computes to.
///
/// The root decides, in its build, who paints the canvas, and the body, built inside it, builds as the root decided.
pub(crate) fn used_style(
    ctx: &mut BuildCtx,
    element: &RetainedElement,
    style: Option<&StyleDesc>,
    own_custom: &CustomProperties,
) -> Option<Arc<StyleDesc>> {
    match role_of(ctx.tree, element)? {
        Role::Root => used_root_style(ctx, element, style, own_custom),
        Role::Body => used_body_style(ctx, element, style),
    }
}

fn used_root_style(ctx: &mut BuildCtx, root: &RetainedElement, style: Option<&StyleDesc>, own_custom: &CustomProperties) -> Option<Arc<StyleDesc>> {
    let tree = ctx.tree;
    let own = style.map_or(VISIBLE, Axes::of);
    let body = body_of(tree);
    let body_axes = body.map(|body| body_overflow(ctx, root, style, own_custom, body));
    let (used, _) = used_overflow(own, body_axes);
    // What the root is painted with decides: a background that a transition is still taking to transparent is its own.
    let paints_own_fill = style.is_some_and(|style| !is_transparent(&style.resolved_fill(&ctx.inherited.colors, &ctx.inherited.lengths)));
    {
        let mut resolved = tree.resolved.borrow_mut();
        let canvas = resolved.canvas_mut();
        canvas.from_body = body.is_some() && !paints_own_fill;
        canvas.root = own;
    }
    (own != used).then(|| rewritten(tree, root, style, Some(used), false))
}

fn used_body_style(ctx: &mut BuildCtx, body: &RetainedElement, style: Option<&StyleDesc>) -> Option<Arc<StyleDesc>> {
    let tree = ctx.tree;
    let (from_body, root) = {
        let resolved = tree.resolved.borrow();
        (resolved.canvas().from_body, resolved.canvas().root)
    };
    let current = style.map_or(VISIBLE, Axes::of);
    let new_axes = used_overflow(root, Some(current)).1.filter(|used| *used != current);
    if !from_body {
        return new_axes.map(|axes| rewritten(tree, body, style, Some(axes), false));
    }
    ctx.retain.paints_for_parent();
    // The fill of the style the body is built with, which the animations, transitions and states of the
    // body have resolved, is what the root paints in the same frame (`paint_canvas`).
    let has_background = style.is_some_and(has_background);
    let fill = style.filter(|_| has_background).map(|style| style.resolved_fill(&ctx.inherited.colors, &ctx.inherited.lengths));
    tree.resolved.borrow_mut().canvas_mut().fill = fill;
    if !has_background {
        return new_axes.map(|axes| rewritten(tree, body, style, Some(axes), false));
    }
    Some(rewritten(tree, body, style, new_axes, true))
}

/// Takes the canvas off the root, once its children are built, for the root context to paint (`root_context`). When the root has no
/// background of its own that is the fill the body was built with; a root that has one has the canvas its own, and paints none of it
/// as its box.
///
/// A colour fills the box of the root, the window. The layers (the body's, or the root's own that the build already put on
/// `el`) are positioned against that box as it is with the document at its start, as a root's background is against the root
/// element's, and scroll with the document, repeating over what it holds as `background-repeat` says: the box of the root does
/// not move, so they follow the offset of the scroll handle, read when the frame is built.
pub(crate) fn paint_canvas<E: gpui::Styled>(mut el: E, tree: &RetainedTree, element: &RetainedElement) -> E {
    if role_of(tree, element) != Some(Role::Root) {
        return el;
    }
    let own_color = el.style().background.take();
    let own_layers = el.style().background_layers.take().unwrap_or_default();
    let mut resolved = tree.resolved.borrow_mut();
    let canvas = resolved.canvas_mut();
    let (color, layers) = match canvas.fill.clone().filter(|_| canvas.from_body) {
        Some(fill) => (fill.color.map(gpui::Fill::from), fill.layers),
        None => (own_color, own_layers),
    };
    canvas.has_layers = !layers.is_empty();
    canvas.painted = Painted { color, layers };
    el
}

/// Whether the canvas of the document has layers as the root was last built.
pub(crate) fn canvas_has_layers(tree: &RetainedTree) -> bool {
    tree.resolved.borrow().canvas().has_layers
}

/// `layer` moved up and left by the distance the document is scrolled.
fn scrolled(mut layer: gpui::BackgroundLayer, left: gpui::Pixels, top: gpui::Pixels) -> gpui::BackgroundLayer {
    let follow = |axis: gpui::BackgroundPositionAxis, by: gpui::Pixels| {
        let by = if axis.from_end { by } else { -by };
        let offset = match axis.offset {
            gpui::LengthPercentage::Length(length) => gpui::LengthPercentage::Length(length + by),
            gpui::LengthPercentage::Percent(percent) => gpui::LengthPercentage::Calc { length: by, percent },
            gpui::LengthPercentage::Calc { length, percent } => gpui::LengthPercentage::Calc { length: length + by, percent },
        };
        gpui::BackgroundPositionAxis { offset, ..axis }
    };
    layer.position = gpui::BackgroundPosition { x: follow(layer.position.x, left), y: follow(layer.position.y, top) };
    layer
}

/// The overflow `element` is painted with, from what is declared, for an element no build has
/// resolved a style for. `own` is what it declares.
pub(crate) fn declared_axes(tree: &RetainedTree, element: &RetainedElement, own: Axes) -> Axes {
    let Some(role) = role_of(tree, element) else {
        return own;
    };
    let axes_of = |element: &RetainedElement| element.style.as_deref().map_or(VISIBLE, Axes::of);
    let root = tree.root_id.and_then(|id| tree.elements.get(&id)).map_or(VISIBLE, axes_of);
    let (root_used, body_used) = used_overflow(root, body_of(tree).map(axes_of));
    match role {
        Role::Root => root_used,
        Role::Body => body_used.unwrap_or(own),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axes(x: Overflow, y: Overflow) -> Axes {
        Axes { x, y }
    }

    const AUTO: Axes = Axes { x: Overflow::Auto, y: Overflow::Auto };
    const HIDDEN: Axes = Axes { x: Overflow::Hidden, y: Overflow::Hidden };

    #[test]
    fn a_page_that_sets_no_overflow_gets_an_auto_viewport() {
        assert_eq!(used_overflow(VISIBLE, None), (AUTO, None));
        assert_eq!(used_overflow(VISIBLE, Some(VISIBLE)), (AUTO, Some(VISIBLE)));
    }

    #[test]
    fn the_body_gives_its_overflow_to_the_viewport_when_the_root_has_none() {
        assert_eq!(used_overflow(VISIBLE, Some(HIDDEN)), (HIDDEN, Some(VISIBLE)));
        assert_eq!(
            used_overflow(VISIBLE, Some(Axes { x: Overflow::Scroll, y: Overflow::Auto })),
            (axes(Overflow::Scroll, Overflow::Auto), Some(VISIBLE))
        );
    }

    #[test]
    fn clip_is_hidden_on_the_viewport() {
        let clip = axes(Overflow::Clip, Overflow::Clip);
        assert_eq!(used_overflow(clip, Some(AUTO)), (HIDDEN, Some(AUTO)));
        assert_eq!(used_overflow(VISIBLE, Some(clip)), (HIDDEN, Some(VISIBLE)));
        assert_eq!(
            used_overflow(VISIBLE, Some(axes(Overflow::Clip, Overflow::Visible))),
            (axes(Overflow::Hidden, Overflow::Auto), Some(VISIBLE))
        );
    }

    #[test]
    fn the_root_keeps_its_own_overflow_and_the_body_its_own() {
        assert_eq!(used_overflow(HIDDEN, Some(AUTO)), (HIDDEN, Some(AUTO)));
        assert_eq!(used_overflow(AUTO, Some(HIDDEN)), (AUTO, Some(HIDDEN)));
        assert_eq!(used_overflow(AUTO, Some(VISIBLE)), (AUTO, Some(VISIBLE)));
    }

    #[test]
    fn a_root_that_is_visible_on_one_axis_only_is_not_visible() {
        // The computed root is never half visible (`visible` beside `hidden` computes to `auto`), but a style that
        // names one axis is, before `Axes::of`: the body keeps its own then, and the axis that is visible becomes `auto`.
        let root = axes(Overflow::Visible, Overflow::Hidden);
        assert_eq!(used_overflow(root, Some(AUTO)), (axes(Overflow::Auto, Overflow::Hidden), Some(AUTO)));
        let root = axes(Overflow::Clip, Overflow::Visible);
        assert_eq!(used_overflow(root, Some(HIDDEN)), (axes(Overflow::Hidden, Overflow::Auto), Some(HIDDEN)));
    }

    #[test]
    fn a_transparent_fill_is_the_canvas_of_the_body() {
        let fill = |color: Option<gpui::Background>| crate::style::Fill { color, layers: Vec::new() };
        assert!(is_transparent(&fill(None)));
        assert!(is_transparent(&fill(Some(gpui::transparent_black().into()))));
        assert!(!is_transparent(&fill(Some(gpui::red().into()))));
        let layered = crate::style::Fill { color: None, layers: vec![crate::css::background::solid_layer(gpui::red(), gpui::BackgroundBox::BorderBox)] };
        assert!(!is_transparent(&layered));
    }

    fn document(root: &str, body: &str) -> RetainedTree {
        let mut tree = RetainedTree::new();
        for (id, kind, style) in [(1, "html", root), (2, "head", "{}"), (3, "body", body), (4, "div", "{}")] {
            tree.create_element(id, kind.to_string());
            tree.set_style_desc(id, serde_json::from_str(style).unwrap());
        }
        tree.set_root(1);
        tree.append_child(1, 2);
        tree.append_child(1, 3);
        tree.append_child(3, 4);
        tree
    }

    fn used(tree: &RetainedTree, id: u64) -> Axes {
        let element = &tree.elements[&id];
        declared_axes(tree, element, element.style.as_deref().map_or(VISIBLE, Axes::of))
    }

    #[test]
    fn the_roles_are_the_root_and_its_first_body() {
        let mut tree = document("{}", "{}");
        tree.create_element(5, "body".to_string());
        tree.append_child(1, 5);
        let role = |id| role_of(&tree, &tree.elements[&id]);
        assert_eq!((role(1), role(2), role(3), role(4), role(5)), (Some(Role::Root), None, Some(Role::Body), None, None));
    }

    #[test]
    fn a_body_without_a_box_gives_nothing() {
        let tree = document("{}", r#"{"display":"none","overflow":"hidden"}"#);
        assert!(body_of(&tree).is_none());
        assert_eq!(used(&tree, 1), AUTO);
    }

    #[test]
    fn declared_axes_apply_the_rules_to_the_declared_styles() {
        let tree = document("{}", r#"{"overflow":"hidden"}"#);
        assert_eq!((used(&tree, 1), used(&tree, 3)), (HIDDEN, VISIBLE));
        let tree = document(r#"{"overflow":"auto"}"#, r#"{"overflow":"hidden"}"#);
        assert_eq!((used(&tree, 1), used(&tree, 3)), (AUTO, HIDDEN));
        let tree = document("{}", "{}");
        assert_eq!((used(&tree, 1), used(&tree, 3), used(&tree, 4)), (AUTO, VISIBLE, VISIBLE));
    }

    #[test]
    fn an_html_style_change_names_the_body_that_reads_it() {
        let tree = document("{}", "{}");
        assert_eq!((body_that_reads(&tree, 1), body_that_reads(&tree, 3), body_that_reads(&tree, 4)), (Some(3), None, None));
    }

    #[test]
    fn a_rewrite_of_a_declared_style_is_made_once_per_axes_and_background() {
        let tree = document("{}", r##"{"backgroundColor":"#ff0000"}"##);
        let body = &tree.elements[&3];
        let declared = body.style.as_deref();
        let first = rewritten(&tree, body, declared, Some(HIDDEN), true);
        assert!(Arc::ptr_eq(&first, &rewritten(&tree, body, declared, Some(HIDDEN), true)));
        assert!(!has_background(&first));
        assert_eq!(Axes::of(&first), HIDDEN);
        let kept_background = rewritten(&tree, body, declared, Some(HIDDEN), false);
        assert!(!Arc::ptr_eq(&first, &kept_background));
        assert!(has_background(&kept_background));
        assert!(!Arc::ptr_eq(&first, &rewritten(&tree, body, declared, None, true)));
        let animated = declared.cloned();
        assert!(
            !Arc::ptr_eq(&rewritten(&tree, body, animated.as_ref(), Some(HIDDEN), true), &rewritten(&tree, body, animated.as_ref(), Some(HIDDEN), true)),
            "a style that is not the declared one has no allocation to be kept by"
        );
    }

    #[test]
    fn the_axes_of_every_overflow_pair_have_a_code_of_their_own() {
        let all = [Overflow::Visible, Overflow::Clip, Overflow::Hidden, Overflow::Scroll, Overflow::Auto];
        let mut codes: Vec<usize> = all.iter().flat_map(|x| all.iter().map(move |y| axes_code(axes(*x, *y)))).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), 25);
    }

    #[test]
    fn a_layer_of_the_canvas_follows_the_scroll_of_the_document() {
        let layer = crate::css::background::solid_layer(gpui::red(), gpui::BackgroundBox::BorderBox);
        let moved = scrolled(layer.clone(), gpui::px(30.), gpui::px(200.));
        assert_eq!(moved.position.x.offset, gpui::LengthPercentage::Calc { length: gpui::px(-30.), percent: 0. });
        assert_eq!(moved.position.y.offset, gpui::LengthPercentage::Calc { length: gpui::px(-200.), percent: 0. });
        let mut anchored = layer;
        anchored.position = gpui::BackgroundPosition {
            x: gpui::BackgroundPositionAxis::from_end(gpui::LengthPercentage::Length(gpui::px(10.))),
            y: gpui::BackgroundPositionAxis::from_start(gpui::LengthPercentage::Calc { length: gpui::px(5.), percent: 0.5 }),
        };
        let moved = scrolled(anchored, gpui::px(30.), gpui::px(200.));
        assert_eq!(moved.position.x.offset, gpui::LengthPercentage::Length(gpui::px(40.)), "from the end, the distance grows");
        assert_eq!(moved.position.y.offset, gpui::LengthPercentage::Calc { length: gpui::px(-195.), percent: 0.5 });
    }

    #[test]
    fn only_the_body_has_an_entry_word_and_it_follows_what_the_root_decided() {
        let tree = document("{}", "{}");
        assert_eq!((entry_word(&tree, &tree.elements[&1]), entry_word(&tree, &tree.elements[&4])), (None, None));
        let before = entry_word(&tree, &tree.elements[&3]).unwrap();
        tree.resolved.borrow_mut().canvas_mut().from_body = true;
        let canvas = entry_word(&tree, &tree.elements[&3]).unwrap();
        tree.resolved.borrow_mut().canvas_mut().root = AUTO;
        let scrolling = entry_word(&tree, &tree.elements[&3]).unwrap();
        assert!(before != canvas && canvas != scrolling && before != scrolling);
    }
}
