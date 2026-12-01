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
//! `<html>` reads `<body>`'s style to build, and `<body>` reads `<html>`'s: a change of either
//! rebuilds the other (`RetainedTree::settle_style_change`, `assign_style`), and a pointer state of
//! either is never a patch's (`dispatcher::restyle`), because a patch repaints one element and the
//! canvas is painted by the other.

use std::borrow::Cow;
use std::cell::RefCell;
use std::sync::{Arc, Weak};

use rustc_hash::FxHashMap;

use crate::css::custom_properties::CustomProperties;
use crate::renderer::BuildCtx;
use crate::retained_tree::{RetainedElement, RetainedTree};
use crate::scroll::{Axes, Overflow};
use crate::style::StyleDesc;

/// Which of the two elements an element is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    /// The window's root `<html>`.
    Root,
    /// The first `<body>` child of the root, if it has a box.
    Body,
}

const VISIBLE: Axes = Axes { x: Overflow::Visible, y: Overflow::Visible };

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
fn is_transparent(fill: &crate::style::Fill) -> bool {
    fill.layers.is_empty() && fill.color.as_ref().is_none_or(gpui::Background::is_transparent)
}

fn set_overflow(style: &mut StyleDesc, axes: Axes) {
    let name = |overflow: Overflow| match overflow {
        Overflow::Visible => None,
        Overflow::Clip => Some("clip"),
        Overflow::Hidden => Some("hidden"),
        Overflow::Scroll => Some("scroll"),
        Overflow::Auto => Some("auto"),
    };
    style.overflow = None;
    style.overflow_x = name(axes.x).map(str::to_owned);
    style.overflow_y = name(axes.y).map(str::to_owned);
}

fn take_background(style: &mut StyleDesc, from: &StyleDesc) {
    style.background = from.background.clone();
    style.background_color = from.background_color.clone();
    style.background_image = from.background_image.clone();
    style.background_size = from.background_size.clone();
    style.background_position = from.background_position.clone();
    style.background_repeat = from.background_repeat.clone();
    style.background_origin = from.background_origin.clone();
    style.background_clip = from.background_clip.clone();
    style.keeps_background = from.keeps_background_quad();
}

fn clear_background(style: &mut StyleDesc) {
    take_background(style, &StyleDesc::default());
}

/// What the element declares with its pointer states folded in and its `var()` substituted, which
/// is the style the canvas is made of. Container queries, transitions and the focus variants of
/// the body are not in it (see `docs/fork/deviations.md`).
fn resolved<'a>(ctx: &BuildCtx, element: &'a RetainedElement, parent_custom: &CustomProperties) -> Cow<'a, StyleDesc> {
    let Some(declared) = element.style.as_deref() else {
        return Cow::Owned(StyleDesc::default());
    };
    let states = ctx.pointer_states(element.id, declared, element.has_inert_prop());
    let folded = states.any().then(|| crate::events::state_styles::resolve_pointer_states(declared, states));
    let (substituted, _) = crate::css::var_substitution::substitute_for_element(
        &ctx.focus_styles,
        ctx.focus_handles.contains_key(&element.id),
        element.id,
        Some(folded.as_ref().unwrap_or(declared)),
        parent_custom,
    );
    match (substituted, folded) {
        (Some(substituted), _) => Cow::Owned(*substituted),
        (None, Some(folded)) => Cow::Owned(folded),
        (None, None) => Cow::Borrowed(declared),
    }
}

fn has_background(style: &StyleDesc) -> bool {
    style.background.is_some() || style.background_color.is_some() || style.background_image.is_some() || style.keeps_background_quad()
}

/// The styles that only the overflow of a declared style was rewritten for, by the address of the declared one: nearly
/// every build of the root is one, and a clone of a `StyleDesc` is thousands of bytes (and counted, `perf_counters`).
struct Rewritten {
    /// Keeps the allocation, so the address the entry is keyed by cannot go to another style while the entry lives.
    source: Weak<StyleDesc>,
    axes: Axes,
    used: Arc<StyleDesc>,
}

/// The most styles kept: one for the root and one for the body of each window.
const LIMIT: usize = 64;

thread_local! {
    static REWRITTEN: RefCell<FxHashMap<usize, Rewritten>> = RefCell::new(FxHashMap::default());
}

fn with_overflow(element: &RetainedElement, style: Option<&StyleDesc>, axes: Axes) -> Arc<StyleDesc> {
    let rewrite = || {
        let mut used = style.cloned().unwrap_or_default();
        set_overflow(&mut used, axes);
        Arc::new(used)
    };
    let Some(source) = element.style.as_ref().filter(|source| style.is_some_and(|style| std::ptr::eq(Arc::as_ptr(source), style))) else {
        return rewrite();
    };
    let key = Arc::as_ptr(source) as usize;
    REWRITTEN.with(|kept| {
        let mut kept = kept.borrow_mut();
        if let Some(found) = kept.get(&key).filter(|found| found.axes == axes) {
            return found.used.clone();
        }
        if kept.len() >= LIMIT {
            kept.retain(|_, found| found.source.strong_count() > 0);
            if kept.len() >= LIMIT {
                kept.clear();
            }
        }
        let used = rewrite();
        kept.insert(key, Rewritten { source: Arc::downgrade(source), axes, used: used.clone() });
        used
    })
}

/// The style the root or the body is painted with, if it is not `style`, the one the build
/// resolved. `own_custom` is the custom properties the element computes to.
///
/// Both elements decide from what the root declares, so that they agree on who paints the canvas.
pub(crate) fn used_style(
    ctx: &BuildCtx,
    element: &RetainedElement,
    style: Option<&StyleDesc>,
    own_custom: &CustomProperties,
) -> Option<Arc<StyleDesc>> {
    let tree = ctx.tree;
    let role = role_of(tree, element)?;
    let root = tree.elements.get(&tree.root_id?)?;
    let body = body_of(tree);
    let root_custom = if role == Role::Root { own_custom } else { &ctx.inherited.custom };
    let root_declared = match root.style.as_deref().and_then(|declared| crate::css::var_substitution::resolve(declared, root_custom)) {
        Some(substituted) => Cow::Owned(*substituted),
        None => root.style.as_deref().map_or_else(|| Cow::Owned(StyleDesc::default()), Cow::Borrowed),
    };
    let body_resolved = body.filter(|_| role == Role::Root).map(|body| resolved(ctx, body, root_custom));
    let body_axes = match role {
        Role::Root => body_resolved.as_deref().map(Axes::of),
        Role::Body => style.map(Axes::of),
    };
    let (root_used, body_used) = used_overflow(Axes::of(&root_declared), body_axes);
    let canvas_is_the_body = body.is_some()
        && is_transparent(&root_declared.resolved_fill(&ctx.inherited.colors, &ctx.inherited.lengths));

    let current = style.map_or(VISIBLE, Axes::of);
    match role {
        Role::Root => {
            let donor = body_resolved.as_deref().filter(|body| canvas_is_the_body && has_background(body));
            if donor.is_none() {
                return (current != root_used).then(|| with_overflow(element, style, root_used));
            }
            let mut used = style.cloned().unwrap_or_default();
            set_overflow(&mut used, root_used);
            take_background(&mut used, donor?);
            Some(Arc::new(used))
        }
        Role::Body => {
            let new_axes = body_used.filter(|used| *used != current);
            let clears = canvas_is_the_body && style.is_some_and(has_background);
            if !clears {
                return new_axes.map(|axes| with_overflow(element, style, axes));
            }
            let mut used = style.cloned().unwrap_or_default();
            if let Some(axes) = new_axes {
                set_overflow(&mut used, axes);
            }
            clear_background(&mut used);
            Some(Arc::new(used))
        }
    }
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
        // `visible` beside `hidden` computes to `auto`, so the computed root is never half visible.
        let root = axes(Overflow::Auto, Overflow::Hidden);
        assert_eq!(used_overflow(root, Some(HIDDEN)), (root, Some(HIDDEN)));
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
}
