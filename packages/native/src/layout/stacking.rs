//! Stacking contexts: which elements form one, which are lifted into the nearest, and how far
//! up they sort.
//!
//! CSS orders a positioned element in the nearest stacking context, whatever static boxes sit
//! between it and the context. So are a flex or grid item with a `z-index` (Flexbox 4.3, Grid
//! 9.5: it applies without a `position`) and an element whose composite is applied as a whole
//! (`opacity` below 1, a filter, a mask, a clip path) and an element with a transform, which CSS
//! paints as if positioned with `z-index: 0`. zed does the same for a `Div` flagged `stacking_context()`
//! (`Element::lift_z`): what is lifted is painted and hit tested after the in-flow ones by
//! `(z-index, tree order)`, the negative ones above the context's own background. Where no
//! context is active (a layout root such as a virtual-list row, a deferred layer, a
//! `visibility: hidden` subtree) nothing is lifted and `paint_rank` orders the
//! children of one parent as before.
//!
//! These predicates are the only place that decides it. `build_element` flags the GPUI
//! elements with them and `RetainedTree::elements_at` orders the retained tree with them, so
//! the two cannot drift.

use gpui::{Div, Stateful, Styled};

use crate::color::ColorContext;
use crate::css::length::LengthContext;
use crate::layout::containing_block::Position;
use crate::resolved_style::Resolved;
use crate::retained_tree::{RetainedElement, RetainedTree};
use crate::style::StyleDesc;

/// The `z-index` of an element that is lifted into the nearest stacking context, `auto` being 0.
/// `None` for one in flow, which is not lifted and has no index.
///
/// Lifted are a positioned element, a flex or grid item (`item`) with a `z-index` (the index
/// does not apply to a static box otherwise), and anything that forms a context by its effect
/// group or its transform, at 0: its own `z-index` only counts where it applies.
pub(crate) fn lift_z(resolved: &Resolved, item: bool) -> Option<i32> {
    if resolved.position != Position::Static {
        return Some(resolved.z_index.unwrap_or(0));
    }
    if item && resolved.z_index.is_some() {
        return resolved.z_index;
    }
    (resolved.effect_group || resolved.transformed).then_some(0)
}

pub(crate) fn round_z(z: f64) -> i32 {
    z.round().clamp(-1_000_000.0, 1_000_000.0) as i32
}

/// Where a child paints among its siblings when no stacking context is active, lowest first.
/// Layout is not affected.
///
/// CSS paints negative `z-index` positioned boxes, then in-flow boxes, then positioned boxes by
/// `z-index` (`auto` is 0) in tree order. Only an author-set `position` other than `static`
/// counts as positioned; a lifted static box ranks as one (see `lift_z`).
pub(crate) fn paint_rank(resolved: &Resolved, item: bool) -> i32 {
    match lift_z(resolved, item) {
        None => 0,
        Some(z) if z < 0 => z,
        Some(z) => z + 1,
    }
}

/// Whether the element forms a stacking context of its own: a positioned element with a
/// `z-index` (not `auto`), a `fixed` or `sticky` one, a flex or grid item (`item`) with a
/// `z-index`, an element with `content-visibility` other than `visible` (paint containment), an
/// element with a transform, and anything whose composite is applied as a whole, which is what
/// zed's `effects.rs` does with an effect group. zed cannot see the latter
/// (`element_opacity` is paint-only state), so every one must be flagged.
pub(crate) fn creates_context(resolved: &Resolved, item: bool) -> bool {
    if resolved.position != Position::Static {
        let fixed_or_sticky = matches!(resolved.position, Position::Fixed | Position::Sticky);
        if fixed_or_sticky || resolved.z_index.is_some() {
            return true;
        }
    } else if item && resolved.z_index.is_some() {
        return true;
    }
    resolved.effect_group || resolved.transformed || resolved.content_visibility.contains()
}

/// Whether a `relative` or `absolute` element with `z-index: auto` (`resolved`) may be made the sink of what it holds that is
/// lifted, as an element of `z-index: 0` is, without anything being painted or hit in another order.
///
/// CSS 2.1 Appendix E paints such an element in the step 8 of its context "as if it created a stacking context", except that
/// its positioned descendants with a `z-index` of `auto` or 0, and its descendant contexts, take part in the list of the
/// context around it, in tree order: which puts them right after the element, where they would be were it a context at 0. A
/// descendant with another `z-index` goes to the step 2 or 9 of the context around, so only while none can have one
/// ([`may_leave_z_zero`], [`may_form_context_alone`]) is the element one.
///
/// This is not [`creates_context`]: that is what an element is in CSS, and the walks that order the retained tree read it. What
/// this decides is which context the lifted elements of a build are handed to, which nothing else reads; the flag is
/// [`Div::stacking_context`] for the one and `Node::forms_context` for the other.
pub(crate) fn is_context_candidate(resolved: &Resolved, item: bool) -> bool {
    matches!(resolved.position, Position::Relative | Position::Absolute)
        && resolved.z_index.is_none()
        && !resolved.contents
        && !creates_context(resolved, item)
}

/// Whether `test` holds for `style` or for any block that can be laid over it: a state (and what a state holds), or an
/// `@container` rule. For a property that no block may set, the answer is the same in every state the element is built in.
pub(crate) fn any_block(style: &StyleDesc, test: &dyn Fn(&StyleDesc) -> bool) -> bool {
    test(style)
        || crate::css::var_substitution::state_blocks(style)
            .into_iter()
            .any(|(_, state)| state.is_some_and(|state| any_block(state, test)))
        || style.container_rules.as_ref().is_some_and(|rules| rules.any_style(|block| any_block(block, test)))
}

/// Whether the style of an element, in any block, gives it a `visibility` or can move it (an animation, or a `var()` that may be
/// one): the elements above a context candidate that do are lift barriers when they hide it, and `visible` ones are inside
/// one (`Inherited::visibility_set`). A transition list is not a reason of its own: it runs only from a change of the computed
/// `visibility`, which a block declares or an element above it does.
pub(crate) fn may_set_visibility(style: &StyleDesc) -> bool {
    any_block(style, &|block| {
        block.visibility.is_some()
            || crate::css::var_substitution::holds_key(block, &["visibility"])
            || crate::motion::declares_animation(block)
    })
}

/// Whether `element` alone, apart from what it holds, may be made a context under the rule of [`is_context_candidate`]: it is a
/// candidate by its declared style, and no block that can be laid over that style gives it a `z-index`, a `visibility`, or
/// a run of either, which would give it a `z-index` of its own where it does not declare one or end the lift of what it holds
/// (a hidden element is a lift barrier, `Window::with_lift_barrier`: nothing in it is lifted). The elements above it are the
/// build's to say (`Inherited::visibility_set`), and a run that a script started is the frame's (`Retain::stacking_runs`): they
/// are not part of a scan of the subtree.
pub(crate) fn may_form_context_alone(
    tree: &RetainedTree,
    element: &RetainedElement,
    colors: &ColorContext,
    lengths: &LengthContext,
) -> bool {
    let Some(style) = element.style.as_deref() else {
        return false;
    };
    let declared = Resolved::of_style(style, colors, lengths);
    is_context_candidate(&declared, false)
        && !is_forced_context(tree, element)
        && !is_virtual_row(tree, element)
        && !any_block(style, &|block| {
            block.z_index.is_some()
                || crate::css::var_substitution::holds_key(block, &["zIndex", "position"])
                || crate::motion::declares_animation(block)
        })
        && !may_set_visibility(style)
        && !crate::events::hover_paint::runs_motion(element)
}

/// How far an element reaches from `z-index: 0` when it is lifted into the context it is in (or something below it that is not
/// in a context of its own is): in any state it is built in.
#[derive(Clone, Copy, Default)]
pub(crate) struct ZEscape {
    /// It declares a `z-index` other than 0 in the style or in any block that can be laid over it (a state, a focus variant, an
    /// `@container` rule) or through a `var()`, is animated or moved by Motion (which can give it one: the keyframes are not known
    /// to a scan), or can have a run of a transition give it one from a `z-index` the style no longer declares, which a list that
    /// matches it does when the element is positioned in some state or declares one. `z-index: 0` is not one.
    pub always: bool,
    /// A transition list that matches `z-index` is all that can give it one, which only an item of a flex or grid container
    /// (`Div`'s flag for a `z-index` it takes without a `position`) is lifted by. Whether the element is one is its parent's to
    /// say, and not part of what is cached of the subtree.
    pub as_item: bool,
}

/// [`ZEscape`] of `element`, from its own style only.
pub(crate) fn may_leave_z_zero(element: &RetainedElement) -> ZEscape {
    if crate::events::hover_paint::runs_motion(element) {
        return ZEscape { always: true, as_item: false };
    }
    let Some(style) = element.style.as_deref() else {
        return ZEscape::default();
    };
    let declares = |block: &StyleDesc| block.z_index.is_some() || crate::css::var_substitution::holds_key(block, &["zIndex"]);
    let transitions = crate::motion::can_transition_z_index(style);
    let always = any_block(style, &|block| {
        block.z_index.is_some_and(|z| round_z(z) != 0)
            || crate::css::var_substitution::holds_key(block, &["zIndex"])
            || crate::motion::declares_animation(block)
    }) || (transitions
        && (any_block(style, &declares)
            || any_block(style, &|block| block.position.is_some() || crate::css::var_substitution::holds_key(block, &["position"]))));
    ZEscape { always, as_item: transitions && !always }
}

/// The condition of zed's `Style::group_effect`: opacity below 1 or an animation of it that is
/// current (`animating_opacity`: the element is a group at any opacity it samples, as Chrome's
/// `will-change: opacity` layer, so its lift does not change with the value), a non-empty `filter` or
/// `backdrop-filter`, a mask layer or a mask border, or a clip path other than `none`. `colors` and `lengths`
/// only decide whether a `filter` or `mask` value is valid, and a value that does not parse
/// makes no group. Not `transform`: gpui draws a transformed element through its matrix, and
/// [`creates_context`] and [`lift_z`] give it its stacking context.
pub(crate) fn has_effect_group(style: &StyleDesc, colors: &ColorContext, lengths: &LengthContext) -> bool {
    let filters = |value: &Option<String>| {
        value
            .as_deref()
            .and_then(|value| crate::css::filter::parse_resolved(value, colors, lengths))
            .is_some_and(|filters| !filters.is_empty())
    };
    style.opacity.is_some_and(|opacity| opacity < 1.0)
        || style.animating_opacity
        || filters(&style.filter)
        || filters(&style.backdrop_filter)
        || style
            .resolved_mask(colors, lengths)
            .is_some_and(|layers| !layers.is_empty())
        || style.resolved_mask_border(colors, lengths).is_some()
        || style
            .clip_path
            .as_deref()
            .and_then(|value| crate::css::clip_path::parse(value, lengths))
            .is_some_and(|clip_path| clip_path.is_some())
}

/// Whether a grouping property makes the used `transform-style` of the element `flat` whatever it
/// declares: what is in the element has to be flattened onto its plane before the property can be applied
/// to the whole. This is Chromium's `ComputedStyle::HasGroupingPropertyForUsedTransformStyle3D`
/// (third_party/blink/renderer/core/style/computed_style.h): `opacity` below 1 (or an animation of it), a
/// `filter`, a `clip-path`, a mask, a `backdrop-filter`, and `overflow` other than `visible` on either
/// axis, `clip` included. Chromium also lists `isolation`, `mix-blend-mode`, a view transition name,
/// a box reflection and a `clip` on an out-of-flow box, none of which gpuix has; `contain: paint` is not in
/// its list.
pub(crate) fn groups_descendants(style: &StyleDesc, colors: &ColorContext, lengths: &LengthContext) -> bool {
    let overflow = crate::scroll::Axes::of(style);
    has_effect_group(style, colors, lengths)
        || overflow.x != crate::scroll::Overflow::Visible
        || overflow.y != crate::scroll::Overflow::Visible
}

/// Puts the `z-index` of a lifted element on it, and asks zed to lift it when it is not
/// positioned. zed reads it only from an element it was put on, and every styled element
/// carries it, a `virtual-list` or an `<img>` as well as a `Div`. `style.flex_or_grid_item`
/// says whether the element is an item.
pub(crate) fn apply_z_index<E: Styled>(
    mut el: E,
    style: &StyleDesc,
    colors: &ColorContext,
    lengths: &LengthContext,
) -> E {
    let resolved = Resolved::of_style(style, colors, lengths);
    if let Some(z) = lift_z(&resolved, style.flex_or_grid_item) {
        el.style().z_index = Some(z);
        if resolved.position == Position::Static {
            el = el.lifted();
        }
    }
    el
}

/// Decides again whether `el` is lifted and by which `z-index`, for `folded`: the style it has once
/// a state laid over it was applied. A state alone cannot say (`zIndex` over a base `position`, a
/// `position: static` that ends the lift of a base z-index), and `Resolved` and the retained record
/// of the element are made from the folded style.
pub(crate) fn apply_folded_lift<E: Styled>(
    mut el: E,
    folded: &StyleDesc,
    colors: &ColorContext,
    lengths: &LengthContext,
) -> E {
    let resolved = Resolved::of_style(folded, colors, lengths);
    match lift_z(&resolved, folded.flex_or_grid_item) {
        Some(z) => {
            el.style().z_index = Some(z);
            el.lifted()
        }
        None => el.unlifted(),
    }
}

/// Flags `el` a stacking context when the style says so, or when `forced`: the root of what is
/// built (the window root, a virtual-list row) and an `<anchored>` layer begin with no context
/// around them, so z-index inside them needs one of their own.
pub(crate) fn apply_context(
    el: Stateful<Div>,
    style: Option<&StyleDesc>,
    forced: bool,
    colors: &ColorContext,
    lengths: &LengthContext,
) -> Stateful<Div> {
    if forms_context(style, forced, colors, lengths) {
        el.stacking_context()
    } else {
        el
    }
}

/// Whether [`apply_context`] flags the element. For a caller that holds the element by reference
/// and has to call `stacking_context` itself, since `Div` is the only thing that has it.
pub(crate) fn forms_context(
    style: Option<&StyleDesc>,
    forced: bool,
    colors: &ColorContext,
    lengths: &LengthContext,
) -> bool {
    forced
        || style.is_some_and(|style| {
            creates_context(&Resolved::of_style(style, colors, lengths), style.flex_or_grid_item)
        })
}

/// The retained-tree counterpart of what zed lifts: the `z-index` of `element` if its parent
/// hands it to a stacking context. An `<anchored>` layer is drawn by its own deferred draw, a
/// virtual-list row is a layout root, and `display: contents` makes no box.
pub(crate) fn lifted_z(
    tree: &RetainedTree,
    element: &RetainedElement,
    colors: &ColorContext,
    lengths: &LengthContext,
) -> Option<i32> {
    let resolved = tree.resolved_of(element, colors, lengths);
    if element.element_type == "anchored" || resolved.contents || is_virtual_row(tree, element) {
        return None;
    }
    lift_z(&resolved, is_item(tree, element))
}

/// Whether `element` is an item of a flex or grid container: its box is a child of one. A
/// `display: contents` parent makes no box, so its children are items of the container around
/// it. Only a `div`, `span`, `label`, `form` or `anchored` parent counts, as those are
/// the ones that lay their children out by their own `display`.
pub(crate) fn is_item(tree: &RetainedTree, element: &RetainedElement) -> bool {
    if is_virtual_row(tree, element) {
        return false;
    }
    let mut parent = element.parent;
    while let Some(id) = parent {
        let Some(container) = tree.elements.get(&id) else {
            return false;
        };
        if tree.display_of(container).0 {
            parent = container.parent;
            continue;
        }
        return is_flex_or_grid_container(tree, container);
    }
    false
}

/// Whether `element` lays its children out as a flex or grid container. Of the custom elements
/// only `<anchored>` has children that are laid out; the others (`<input>`, `<img>`, `<code-block>`,
/// ...) draw themselves.
pub(crate) fn is_flex_or_grid_container(tree: &RetainedTree, element: &RetainedElement) -> bool {
    (crate::text::inline::is_host_container(element) || element.element_type == "anchored")
        && tree.display_of(element).1
}

/// Whether `element` is a context whatever its style says. The counterpart of the `forced`
/// flag of `apply_context`.
pub(crate) fn is_forced_context(tree: &RetainedTree, element: &RetainedElement) -> bool {
    tree.root_id == Some(element.id)
        || element.element_type == "anchored"
        || is_virtual_row(tree, element)
}

/// Whether the root of what is built, `element`, is the row of a virtual list. The list prepaints a row inside a
/// lift barrier, which hands nothing to the context around the list: the root of a row does not lift, whatever its
/// position, `z-index` or composite, as [`lifted_z`] says of the retained tree.
pub(crate) fn absorbs_lift(tree: &RetainedTree, element: &RetainedElement, stacking_root: bool) -> bool {
    stacking_root && is_virtual_row(tree, element)
}

/// Says `unlifted()` of a row root, last: after the style, and after the focus variants, which decide the lift
/// again from the style they fold. It is not part of the style, so the cached application of a row's style is the
/// same as another host's, and nothing clones a `StyleDesc` to carry it.
pub(crate) fn absorb_lift<E: Styled>(el: E, absorbed: bool) -> E {
    if absorbed { el.unlifted() } else { el }
}

pub(crate) fn is_virtual_row(tree: &RetainedTree, element: &RetainedElement) -> bool {
    element
        .parent
        .and_then(|parent| tree.elements.get(&parent))
        .is_some_and(|parent| parent.element_type == "virtual-list")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::color::Scheme;

    fn style(position: Option<&str>, z_index: Option<f64>) -> StyleDesc {
        StyleDesc {
            position: position.map(str::to_string),
            z_index,
            ..Default::default()
        }
    }

    fn context_of(style: &StyleDesc) -> bool {
        item_context_of(style, false)
    }

    fn resolved(style: &StyleDesc) -> Resolved {
        Resolved::of_style(style, &ColorContext::root(Scheme::Light), &LengthContext::for_tests())
    }

    fn item_context_of(style: &StyleDesc, item: bool) -> bool {
        creates_context(&resolved(style), item)
    }

    fn lift_of(style: &StyleDesc, item: bool) -> Option<i32> {
        lift_z(&resolved(style), item)
    }

    fn rank_of(style: Option<&StyleDesc>, item: bool) -> i32 {
        paint_rank(&style.map_or(Resolved::UNSTYLED, resolved), item)
    }

    #[test]
    fn in_flow_children_paint_below_positioned_ones() {
        assert_eq!(rank_of(None, false), 0);
        assert_eq!(rank_of(Some(&style(None, Some(5.0))), false), 0);
        assert_eq!(rank_of(Some(&style(Some("static"), None)), false), 0);
        assert!(rank_of(Some(&style(Some("relative"), None)), false) > 0);
        assert!(rank_of(Some(&style(Some("absolute"), None)), false) > 0);
    }

    #[test]
    fn z_index_orders_positioned_children() {
        let rank = |z| rank_of(Some(&style(Some("absolute"), z)), false);
        assert!(rank(Some(-1.0)) < 0);
        assert!(rank(Some(-2.0)) < rank(Some(-1.0)));
        assert_eq!(rank(None), rank(Some(0.0)));
        assert!(rank(Some(1.0)) > rank(Some(0.0)));
    }

    #[test]
    fn only_a_positioned_element_has_a_z_index_and_auto_is_zero() {
        assert_eq!(lift_z(&Resolved::UNSTYLED, false), None);
        assert_eq!(lift_of(&style(None, Some(5.0)), false), None);
        assert_eq!(lift_of(&style(Some("static"), Some(5.0)), false), None);
        for position in ["relative", "absolute", "fixed", "sticky"] {
            assert_eq!(lift_of(&style(Some(position), None), false), Some(0), "{position}");
            assert_eq!(lift_of(&style(Some(position), Some(0.0)), false), Some(0), "{position}");
            assert_eq!(lift_of(&style(Some(position), Some(-3.0)), false), Some(-3), "{position}");
        }
    }

    #[test]
    fn a_z_index_is_rounded_and_clamped() {
        let z = |z| lift_of(&style(Some("relative"), Some(z)), false);
        assert_eq!(z(2.4), Some(2));
        assert_eq!(z(2.6), Some(3));
        assert_eq!(z(f64::INFINITY), Some(1_000_000));
        assert_eq!(z(f64::NEG_INFINITY), Some(-1_000_000));
        assert_eq!(z(f64::NAN), Some(0));
    }

    #[test]
    fn the_z_index_reaches_the_gpui_style_of_a_positioned_element_only() {
        let z = |position: Option<&str>| {
            let mut el = gpui::div();
            el = apply_z_index(
                el,
                &style(position, Some(7.0)),
                &ColorContext::root(Scheme::Light),
                &LengthContext::for_tests(),
            );
            el.style().z_index
        };
        assert_eq!(z(Some("relative")), Some(7));
        assert_eq!(z(Some("static")), None);
        assert_eq!(z(None), None);
    }

    #[test]
    fn a_positioned_element_is_a_context_with_a_z_index_not_with_auto() {
        assert!(!context_of(&style(Some("relative"), None)));
        assert!(!context_of(&style(Some("absolute"), None)));
        assert!(context_of(&style(Some("relative"), Some(0.0))));
        assert!(context_of(&style(Some("absolute"), Some(-1.0))));
        // zed's z-index only means something on a positioned element.
        assert!(!context_of(&style(Some("static"), Some(1.0))));
        assert!(!context_of(&style(None, Some(1.0))));
    }

    #[test]
    fn fixed_and_sticky_are_always_a_context() {
        assert!(context_of(&style(Some("fixed"), None)));
        assert!(context_of(&style(Some("sticky"), None)));
    }

    fn with(edit: impl FnOnce(&mut StyleDesc)) -> StyleDesc {
        let mut style = StyleDesc::default();
        edit(&mut style);
        style
    }

    #[test]
    fn an_element_composited_as_a_whole_is_a_context() {
        assert!(!context_of(&StyleDesc::default()));
        assert!(!context_of(&with(|s| s.opacity = Some(1.0))));
        assert!(context_of(&with(|s| s.opacity = Some(0.99))));
        assert!(context_of(&with(|s| s.opacity = Some(0.0))));
        assert!(context_of(&with(|s| s.filter = Some("blur(2px)".into()))));
        assert!(context_of(&with(|s| s.backdrop_filter = Some("blur(4px)".into()))));
        assert!(context_of(&with(|s| {
            s.mask_image = Some("linear-gradient(black, transparent)".into())
        })));
        assert!(context_of(&with(|s| s.clip_path = Some("inset(2px)".into()))));
        assert!(context_of(&with(|s| {
            s.mask_border_source = Some("linear-gradient(black, transparent)".into())
        })));
        assert!(context_of(&with(|s| {
            s.mask_border = Some("linear-gradient(black, transparent) 10 fill".into())
        })));
    }

    #[test]
    fn a_value_that_makes_no_effect_group_makes_no_context() {
        assert!(!context_of(&with(|s| s.filter = Some("none".into()))));
        assert!(!context_of(&with(|s| s.filter = Some("bogus(1)".into()))));
        assert!(!context_of(&with(|s| s.backdrop_filter = Some("none".into()))));
        assert!(!context_of(&with(|s| s.mask_image = Some("none".into()))));
        assert!(!context_of(&with(|s| s.mask_border_source = Some("none".into()))));
        assert!(!context_of(&with(|s| s.mask_border = Some("bogus".into()))));
        assert!(!context_of(&with(|s| s.mask_border_slice = Some("10".into()))));
        assert!(!context_of(&with(|s| s.clip_path = Some("none".into()))));
        assert!(!context_of(&with(|s| s.clip_path = Some("bogus".into()))));
    }

    #[test]
    fn an_element_with_a_transform_is_a_context_painted_in_the_layer_of_z_index_0() {
        for set in [
            |s: &mut StyleDesc| s.transform = Some("translateX(0)".into()),
            |s: &mut StyleDesc| s.translate = Some("0".into()),
            |s: &mut StyleDesc| s.rotate = Some("0deg".into()),
            |s: &mut StyleDesc| s.scale = Some("1".into()),
        ] {
            let transformed = with(set);
            assert!(context_of(&transformed));
            assert_eq!(lift_of(&transformed, false), Some(0));
            assert!(!resolved(&transformed).effect_group, "gpui draws it through a matrix, not as a group");
        }
        // A positioned one keeps its own `z-index`.
        let positioned = StyleDesc { transform: Some("scale(2)".into()), ..style(Some("relative"), Some(3.0)) };
        assert_eq!(lift_of(&positioned, false), Some(3));
    }

    #[test]
    fn a_transform_that_is_none_or_not_valid_makes_no_context() {
        assert!(!context_of(&with(|s| s.transform = Some("none".into()))));
        assert!(!context_of(&with(|s| s.transform = Some("bogus(1)".into()))));
        assert!(!context_of(&with(|s| s.transform = Some("rotate(45)".into()))));
        assert!(!context_of(&with(|s| s.translate = Some("none".into()))));
        assert!(!context_of(&with(|s| s.scale = Some("2px".into()))));
        assert!(!context_of(&with(|s| s.transform_origin = Some("0 0".into()))));
    }

    #[test]
    fn a_perspective_or_preserve_3d_is_a_context_where_chromium_makes_one() {
        for set in [
            |s: &mut StyleDesc| s.perspective = Some("400px".into()),
            |s: &mut StyleDesc| s.perspective = Some("0px".into()),
            |s: &mut StyleDesc| s.transform_style = Some("preserve-3d".into()),
            |s: &mut StyleDesc| {
                // A grouping property makes the used value flat, and the declared one is the context.
                s.transform_style = Some("preserve-3d".into());
                s.overflow = Some("hidden".into());
            },
        ] {
            let deep = with(set);
            assert!(context_of(&deep));
            assert_eq!(lift_of(&deep, false), Some(0));
        }
        for set in [
            |s: &mut StyleDesc| s.perspective = Some("none".into()),
            |s: &mut StyleDesc| s.perspective = Some("-1px".into()),
            |s: &mut StyleDesc| s.perspective = Some("50%".into()),
            |s: &mut StyleDesc| s.perspective_origin = Some("0 0".into()),
            |s: &mut StyleDesc| s.transform_style = Some("flat".into()),
            |s: &mut StyleDesc| s.transform_style = Some("bogus".into()),
            |s: &mut StyleDesc| s.backface_visibility = Some("hidden".into()),
        ] {
            assert!(!context_of(&with(set)));
        }
    }

    #[test]
    fn a_grouping_property_makes_the_used_transform_style_flat() {
        let (colors, lengths) = (ColorContext::root(crate::color::Scheme::Light), LengthContext::initial(0.0, 0.0));
        let groups = |style: &StyleDesc| groups_descendants(style, &colors, &lengths);
        assert!(!groups(&StyleDesc::default()));
        assert!(!groups(&with(|s| s.opacity = Some(1.0))));
        assert!(!groups(&with(|s| s.overflow = Some("visible".into()))));
        assert!(!groups(&with(|s| s.filter = Some("none".into()))));
        for set in [
            |s: &mut StyleDesc| s.overflow = Some("hidden".into()),
            |s: &mut StyleDesc| s.overflow = Some("clip".into()),
            |s: &mut StyleDesc| s.overflow_x = Some("auto".into()),
            |s: &mut StyleDesc| s.opacity = Some(0.99),
            |s: &mut StyleDesc| s.filter = Some("blur(1px)".into()),
            |s: &mut StyleDesc| s.backdrop_filter = Some("blur(1px)".into()),
            |s: &mut StyleDesc| s.clip_path = Some("inset(0)".into()),
            |s: &mut StyleDesc| s.mask_image = Some("linear-gradient(black, black)".into()),
            |s: &mut StyleDesc| s.animating_opacity = true,
        ] {
            assert!(groups(&with(set)));
        }
    }

    #[test]
    fn motion_keys_make_a_context_only_off_their_defaults() {
        assert!(!context_of(&with(|s| s.x = Some(serde_json::from_str("0").unwrap()))));
        assert!(!context_of(&with(|s| s.motion_scale = Some(1.0))));
        assert!(!context_of(&with(|s| {
            s.motion_rotate = Some(0.0);
            s.skew_x = Some(0.0);
        })));
        // Motion's `none` replaces a static transform it is rebuilt from.
        assert!(!context_of(&with(|s| {
            s.transform = Some("scale(2)".into());
            s.x = Some(serde_json::from_str("0").unwrap());
        })));
        let moved = with(|s| s.x = Some(serde_json::from_str("10").unwrap()));
        assert!(context_of(&moved));
        assert_eq!(lift_of(&moved, false), Some(0));
        assert!(context_of(&with(|s| s.scale_y = Some(0.0))));
    }

    #[test]
    fn a_flex_or_grid_item_has_a_z_index_without_a_position() {
        for item in [style(None, Some(3.0)), style(Some("static"), Some(-2.0))] {
            let z = item.z_index.unwrap() as i32;
            assert_eq!(lift_of(&item, true), Some(z));
            assert_eq!(lift_of(&item, false), None);
            assert!(item_context_of(&item, true));
            assert!(!item_context_of(&item, false));
        }
        // `auto` is a static box that paints in tree order, like an inline-block.
        assert_eq!(lift_of(&style(None, None), true), None);
        assert!(!item_context_of(&style(None, None), true));
        // Zero is not auto: it makes a context and joins the layer of the positioned boxes.
        assert_eq!(lift_of(&style(None, Some(0.0)), true), Some(0));
        assert!(item_context_of(&style(None, Some(0.0)), true));
        assert!(rank_of(Some(&style(None, Some(0.0))), true) > 0);
        assert!(rank_of(Some(&style(None, Some(-1.0))), true) < 0);
        assert_eq!(rank_of(Some(&style(None, Some(1.0))), false), 0);
    }

    #[test]
    fn a_positioned_item_keeps_its_own_z_index() {
        assert_eq!(lift_of(&style(Some("relative"), Some(4.0)), true), Some(4));
        assert_eq!(lift_of(&style(Some("relative"), None), true), Some(0));
    }

    #[test]
    fn an_element_with_an_effect_group_paints_in_the_zero_layer_whatever_its_position() {
        let faded = with(|s| s.opacity = Some(0.5));
        assert_eq!(lift_of(&faded, false), Some(0));
        assert_eq!(lift_of(&faded, true), Some(0));
        assert!(rank_of(Some(&faded), false) > 0);
        for edit in [
            (|s: &mut StyleDesc| s.filter = Some("blur(2px)".into())) as fn(&mut StyleDesc),
            |s| s.backdrop_filter = Some("blur(4px)".into()),
            |s| s.mask_image = Some("linear-gradient(black, transparent)".into()),
            |s| s.clip_path = Some("inset(2px)".into()),
        ] {
            assert_eq!(lift_of(&with(edit), false), Some(0));
        }
        assert_eq!(lift_of(&with(|s| s.opacity = Some(1.0)), false), None);
        assert_eq!(lift_of(&with(|s| s.filter = Some("none".into())), false), None);
    }

    #[test]
    fn a_z_index_applies_to_an_effect_group_only_where_it_applies_at_all() {
        let faded = |z, position: Option<&str>| StyleDesc {
            opacity: Some(0.5),
            position: position.map(str::to_string),
            z_index: Some(z),
            ..Default::default()
        };
        // Static and not an item: the index is ignored, the group still paints at 0.
        assert_eq!(lift_of(&faded(7.0, None), false), Some(0));
        assert_eq!(lift_of(&faded(7.0, None), true), Some(7));
        assert_eq!(lift_of(&faded(7.0, Some("relative")), false), Some(7));
    }

    #[test]
    fn a_lifted_static_element_asks_zed_to_lift_it() {
        let lifts = |style: &StyleDesc| {
            let mut el = gpui::div();
            el = apply_z_index(
                el,
                style,
                &ColorContext::root(Scheme::Light),
                &LengthContext::for_tests(),
            );
            (el.style().z_index, el.style().lifts)
        };
        let item = StyleDesc {
            z_index: Some(3.0),
            flex_or_grid_item: true,
            ..Default::default()
        };
        assert_eq!(lifts(&item), (Some(3), Some(true)));
        assert_eq!(lifts(&with(|s| s.opacity = Some(0.5))), (Some(0), Some(true)));
        // A positioned element is lifted by zed already.
        assert_eq!(lifts(&style(Some("relative"), Some(3.0))), (Some(3), None));
        assert_eq!(lifts(&style(None, Some(3.0))), (None, None));
        assert_eq!(lifts(&StyleDesc::default()), (None, None));
    }

    #[test]
    fn the_root_of_a_row_is_not_lifted_whatever_lifts_a_style() {
        let colors = ColorContext::root(Scheme::Light);
        let lengths = LengthContext::for_tests();
        // A focus variant laid over the element decides the lift again from the style it folds.
        let over = StyleDesc { z_index: Some(4.0), position: Some("relative".to_string()), ..Default::default() };
        for base in [
            style(Some("relative"), None),
            style(Some("relative"), Some(3.0)),
            style(Some("sticky"), None),
            with(|s| s.opacity = Some(0.5)),
        ] {
            let built = |absorbed: bool| {
                let mut el = apply_z_index(gpui::div().relative(), &base, &colors, &lengths);
                let applied = el.style().lift_z();
                let folded = crate::events::state_styles::overlay(&base, &over);
                let el = apply_folded_lift(apply_z_index(el, &over, &colors, &lengths), &folded, &colors, &lengths);
                (applied, absorb_lift(el, absorbed).style().lift_z())
            };
            // Without the row, the style and the variant do lift the element, so the check below has something to undo.
            let (applied, folded) = built(false);
            assert!(applied.is_some(), "{base:?}");
            assert_eq!(folded, Some(4), "{base:?}");
            assert_eq!(built(true).1, None, "{base:?}");
        }
    }

    #[test]
    fn a_row_root_says_unlifted_after_the_lift_not_before_it() {
        let colors = ColorContext::root(Scheme::Light);
        let lengths = LengthContext::for_tests();
        let folded = style(Some("relative"), Some(4.0));
        // What the order protects: the fold of a focus variant lifts again whatever was said before it.
        let mut early = apply_folded_lift(absorb_lift(gpui::div(), true), &folded, &colors, &lengths);
        assert_eq!(early.style().lift_z(), Some(4));
        let mut late = absorb_lift(apply_folded_lift(gpui::div(), &folded, &colors, &lengths), true);
        assert_eq!(late.style().lift_z(), None);
    }

    #[test]
    fn an_element_that_is_no_row_root_keeps_its_lift() {
        let colors = ColorContext::root(Scheme::Light);
        let lengths = LengthContext::for_tests();
        let mut el = absorb_lift(apply_z_index(gpui::div().relative(), &style(Some("relative"), Some(3.0)), &colors, &lengths), false);
        assert_eq!(el.style().lift_z(), Some(3));
    }

    #[test]
    fn a_state_laid_over_an_element_decides_its_lift_from_the_folded_style() {
        let colors = ColorContext::root(Scheme::Light);
        let lengths = LengthContext::for_tests();
        let lift = |base: &StyleDesc, state: &StyleDesc| {
            // As a focus variant is applied: the element is built from the base, the state refines it
            // on its own, and the style the two make has the last word.
            let mut el = apply_z_index(gpui::div(), base, &colors, &lengths);
            el = apply_z_index(el, state, &colors, &lengths);
            let folded = crate::events::state_styles::overlay(base, state);
            el = apply_folded_lift(el, &folded, &colors, &lengths);
            let lift = el.style().lift_z();
            // What the retained record says of the same style.
            assert_eq!(lift, lift_of(&folded, base.flex_or_grid_item));
            lift
        };
        let z_index = |z: f64| StyleDesc { z_index: Some(z), ..Default::default() };
        // A z-index over a positioned base, which the state alone cannot lift.
        assert_eq!(lift(&style(Some("relative"), None), &z_index(5.0)), Some(5));
        // A position that ends the lift of a base z-index.
        assert_eq!(lift(&style(Some("relative"), Some(5.0)), &style(Some("static"), None)), None);
        // Both from the state.
        assert_eq!(lift(&StyleDesc::default(), &style(Some("relative"), Some(5.0))), Some(5));
        // An item of a flex container takes a z-index from the state: the flag is of the element.
        let item = StyleDesc { flex_or_grid_item: true, ..Default::default() };
        assert_eq!(lift(&item, &z_index(5.0)), Some(5));
        assert_eq!(lift(&StyleDesc::default(), &z_index(5.0)), None);
    }

    fn container_tree(display: Option<&str>, parent_type: &str) -> RetainedTree {
        let mut tree = RetainedTree::new();
        tree.create_element(1, "div".into());
        tree.create_element(2, parent_type.into());
        tree.create_element(3, "div".into());
        for (id, display) in [(1, None), (2, display), (3, None)] {
            tree.set_style_arc(
                id,
                Arc::new(StyleDesc {
                    display: display.map(str::to_string),
                    ..Default::default()
                }),
            );
        }
        tree.set_root(1);
        tree.append_child(1, 2);
        tree.append_child(2, 3);
        tree
    }

    #[test]
    fn a_child_of_a_flex_or_grid_container_is_an_item() {
        let item = |display, parent_type| {
            let tree = container_tree(display, parent_type);
            is_item(&tree, &tree.elements[&3])
        };
        assert!(item(Some("flex"), "div"));
        assert!(item(Some("grid"), "span"));
        assert!(!item(Some("block"), "div"));
        assert!(!item(None, "div"));
        // `<anchored>` is a flex column unless the author gives it a `display`.
        assert!(item(None, "anchored"));
        assert!(item(Some("grid"), "anchored"));
        assert!(!item(Some("block"), "anchored"));
        // The other custom elements draw themselves and have no laid out children.
        assert!(!item(Some("flex"), "input"));
        assert!(!item(Some("flex"), "img"));
    }

    #[test]
    fn a_display_contents_parent_hands_its_children_to_the_container_around_it() {
        let mut tree = container_tree(Some("flex"), "div");
        tree.create_element(4, "div".into());
        tree.set_style_arc(
            4,
            Arc::new(StyleDesc {
                display: Some("contents".into()),
                ..Default::default()
            }),
        );
        tree.create_element(5, "div".into());
        tree.set_style_desc(5, StyleDesc::default());
        tree.append_child(2, 4);
        tree.append_child(4, 5);
        assert!(is_item(&tree, &tree.elements[&5]));
        assert!(!is_item(&tree, &tree.elements[&1]));
        // The root has no parent, and the contents element is no item of its own.
        let tree = container_tree(Some("block"), "div");
        assert!(!is_item(&tree, &tree.elements[&1]));
    }

    #[test]
    fn a_virtual_list_row_is_no_item() {
        let mut tree = container_tree(Some("flex"), "virtual-list");
        tree.set_style_arc(
            2,
            Arc::new(StyleDesc {
                display: Some("flex".into()),
                ..Default::default()
            }),
        );
        assert!(!is_item(&tree, &tree.elements[&3]));
    }

    fn tree(nodes: &[(u64, &str, Option<&str>)]) -> RetainedTree {
        let mut tree = RetainedTree::new();
        for (id, kind, display) in nodes {
            tree.create_element(*id, kind.to_string());
            let style = StyleDesc {
                position: Some("relative".into()),
                display: display.map(str::to_string),
                ..Default::default()
            };
            tree.set_style_desc(*id, style);
        }
        tree.set_root(nodes[0].0);
        for window in nodes.windows(2) {
            tree.append_child(window[0].0, window[1].0);
        }
        tree
    }

    #[test]
    fn what_zed_does_not_lift_is_not_lifted_on_the_retained_tree() {
        let tree = tree(&[
            (1, "div", None),
            (2, "anchored", None),
            (3, "div", Some("contents")),
            (4, "virtual-list", None),
            (5, "div", None),
        ]);
        let lifted = |id: u64| {
            lifted_z(
                &tree,
                &tree.elements[&id],
                &ColorContext::root(Scheme::Light),
                &LengthContext::for_tests(),
            )
        };
        assert_eq!(lifted(1), Some(0));
        assert_eq!(lifted(2), None);
        assert_eq!(lifted(3), None);
        assert_eq!(lifted(4), Some(0));
        // A row is the root of its own layout.
        assert_eq!(lifted(5), None);
    }

    #[test]
    fn the_root_a_layer_and_a_row_are_contexts_whatever_their_style() {
        let tree = tree(&[
            (1, "div", None),
            (2, "div", None),
            (3, "anchored", None),
            (4, "virtual-list", None),
            (5, "div", None),
        ]);
        let forced = |id: u64| is_forced_context(&tree, &tree.elements[&id]);
        assert!(forced(1));
        assert!(!forced(2));
        assert!(forced(3));
        assert!(!forced(4));
        assert!(forced(5));
    }

    /// The element 2 of `1 > 2 > 3` styled by `json`.
    fn lone(json: &str) -> RetainedTree {
        let mut tree = RetainedTree::new();
        for id in 1..=3 {
            tree.create_element(id, "div".into());
        }
        tree.set_root(1);
        tree.append_child(1, 2);
        tree.append_child(2, 3);
        tree.set_style_arc(2, Arc::new(serde_json::from_str(json).expect("a style")));
        tree
    }

    #[test]
    fn only_a_relative_or_absolute_element_with_a_z_index_of_auto_is_a_candidate() {
        let candidate = |position, z| is_context_candidate(&resolved(&style(position, z)), false);
        assert!(candidate(Some("relative"), None));
        assert!(candidate(Some("absolute"), None));
        assert!(!candidate(None, None));
        assert!(!candidate(Some("static"), None));
        // Contexts already.
        assert!(!candidate(Some("relative"), Some(0.0)));
        assert!(!candidate(Some("fixed"), None));
        assert!(!candidate(Some("sticky"), None));
        let faded = StyleDesc { position: Some("relative".into()), opacity: Some(0.5), ..Default::default() };
        assert!(!is_context_candidate(&resolved(&faded), false));
    }

    #[test]
    fn an_element_may_leave_z_zero_by_any_block_a_run_or_a_var() {
        let leaves = |json: &str| {
            let tree = lone(json);
            let escape = may_leave_z_zero(&tree.elements[&2]);
            (escape.always, escape.as_item)
        };
        assert_eq!(leaves(r#"{"position":"absolute"}"#), (false, false));
        assert_eq!(leaves(r#"{"position":"absolute","zIndex":0}"#), (false, false));
        assert_eq!(leaves(r#"{"position":"absolute","zIndex":0.4}"#), (false, false));
        assert_eq!(leaves(r#"{"position":"absolute","transition":"color 1s"}"#), (false, false));
        assert_eq!(leaves(r#"{"position":"absolute","zIndex":1}"#), (true, false));
        assert_eq!(leaves(r#"{"position":"absolute","zIndex":-1}"#), (true, false));
        assert_eq!(leaves(r#"{"hover":{"zIndex":2}}"#), (true, false));
        assert_eq!(leaves(r#"{"position":"absolute","transition":"all 1s"}"#), (true, false));
        assert_eq!(leaves(r#"{"hover":{"position":"absolute"},"transition":"all 1s"}"#), (true, false));
        assert_eq!(leaves(r#"{"zIndex":0,"transition":"all 1s"}"#), (true, false));
        assert_eq!(leaves(r#"{"position":"absolute","animation":"rise 1s"}"#), (true, false));
        // Not positioned and declaring no z-index: a transition of one is a run only where the element is an item, which its parent says.
        assert_eq!(leaves(r#"{"transition":"all 1s"}"#), (false, true));
        assert_eq!(leaves(r#"{"transition":"z-index 1s"}"#), (false, true));
    }

    #[test]
    fn an_element_may_set_visibility_by_any_block_a_var_or_an_animation() {
        let sets = |json: &str| {
            let tree = lone(json);
            may_set_visibility(tree.elements[&2].style.as_deref().expect("a style"))
        };
        assert!(!sets(r#"{"position":"relative","transition":"all 1s"}"#), "a list alone changes nothing that is not declared");
        assert!(sets(r#"{"visibility":"visible"}"#));
        assert!(sets(r#"{"hover":{"visibility":"hidden"}}"#));
        assert!(sets(r#"{"animation":"blink 1s"}"#));
        assert!(sets(r#"{"focus":{"animation":"blink 1s"}}"#));
    }

    #[test]
    fn a_context_candidate_alone_declares_no_z_index_visibility_or_run() {
        let alone = |json: &str| {
            let tree = lone(json);
            may_form_context_alone(&tree, &tree.elements[&2], &ColorContext::root(Scheme::Light), &LengthContext::for_tests())
        };
        assert!(alone(r#"{"position":"relative"}"#));
        assert!(alone(r#"{"position":"absolute","transition":"all 1s"}"#));
        assert!(!alone(r#"{"position":"relative","zIndex":0}"#));
        assert!(!alone(r#"{"position":"relative","active":{"zIndex":0}}"#));
        assert!(!alone(r#"{"position":"relative","visibility":"visible"}"#));
        assert!(!alone(r#"{"position":"relative","focus":{"visibility":"hidden"}}"#));
        assert!(!alone(r#"{"position":"relative","animation":"rise 1s"}"#));
        assert!(!alone(r#"{"position":"relative","hover":{"animation":"rise 1s"}}"#));
        assert!(!alone(r#"{}"#));
    }
}
