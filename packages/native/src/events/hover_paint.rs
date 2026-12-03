//! Whether a hover only changes how an element paints.
//!
//! A hover that restyles builds the elements it restyled again. When the only properties its
//! refinement changes are ones that change what the element paints (a colour, an opacity that
//! keeps the element in the same kind of layer, the colour of a shadow), the new build lays out
//! as the one before did, registers what it registered and paints the same operations with other
//! values, and a patch frame can write it over the frame shown (`docs/fork/patch-frames.md`,
//! "Hover patches"). Anything else, a size, a font, a transform, a cursor, a transition that
//! the hover starts on more than a colour, is for a frame built whole.
//!
//! The comparison is made on the styles the refinement resolves to, not on the refinement: it
//! copies the paint properties of the style with the state onto the one without, and the two must
//! be equal after that, so a property this module does not know about is not paint-only.
//!
//! A patch writes the primitives of an operation over the ones it had, so the operations must be
//! the same ones. gpui paints no quad for a transparent border and no glyph for a transparent
//! text, so a colour that is invisible in one style and visible in the other adds or takes away an
//! operation, and is not paint-only here: it is a frame built whole. The background is the
//! exception: an element whose hover gives it a background keeps its quad when the colour is
//! transparent or there is none (`StyleDesc::keeps_background_quad`), so the quad is there in both
//! styles and the colour is written over it.

use crate::color::{ColorContext, Scheme};
use crate::css::length::LengthContext;
use crate::events::state_styles::{resolve_pointer_states, PointerStates};
use crate::retained_tree::{ControlStyles, RetainedElement, RetainedTree};
use crate::style::{BackgroundValue, StyleDesc};

/// The most elements a root that a patch repaints holds. A frame built whole that rebuilds the root builds all
/// of them (what is in it is recorded by no root of its own), so a root is kept to a row, a card or a small
/// control, and a page of cards is not one: its cards are.
pub(crate) const PATCH_ROOT_MAX_ELEMENTS: u32 = 64;

/// The properties whose `var()` declaration a hover that paints only may hold: a colour, and what draws one. What one
/// resolves to is checked against the custom properties of the element when the hover happens (`hover_vars`); that it
/// cannot lift the element or lay it out is what the key says.
const PAINT_KEYS: [&str; 19] = [
    "color",
    "backgroundColor",
    "background",
    "outline",
    "outlineColor",
    "textDecorationColor",
    "boxShadow",
    "border",
    "borderBlock",
    "borderInline",
    "borderColor",
    "borderTop",
    "borderRight",
    "borderBottom",
    "borderLeft",
    "borderTopColor",
    "borderRightColor",
    "borderBottomColor",
    "borderLeftColor",
];

/// The properties of a transition that say when and how it runs and never on what (`transition-property` and the shorthand
/// do): a `var()` in one cannot lift or lay out anything, and Tailwind's `transition` holds two (`var(--tw-duration, ...)` and
/// a timing function).
const TIMING_KEYS: [&str; 4] = ["transitionDuration", "transitionTimingFunction", "transitionDelay", "transitionBehavior"];

/// Properties that cannot lift an element or form a stacking context, and are not a hover's paint (a hover that changes one is
/// for a frame built whole: a longer outline moves what is painted in kind, not in value, and a cursor or a `pointer-events`
/// is no paint at all). They are what a `:focus-visible` outline, Tailwind's `outline-2 outline-offset-2` and the `disabled:pointer-events-none`
/// that a design-system button carries declare beside the colours of [`PAINT_KEYS`]: an outline is painted over the box and
/// out of the flow, whatever its width, style and offset, and neither of the other two reaches a paint order.
const INERT_KEYS: [&str; 5] = ["outlineWidth", "outlineStyle", "outlineOffset", "cursor", "pointerEvents"];

/// The keys that leave what an element lifts as it is declared, in a `var()` declaration or in a block of a state that declares
/// nothing else (`block_restacks`): [`PAINT_KEYS`], [`TIMING_KEYS`] and [`INERT_KEYS`]. An opacity, a transform (and its
/// parts), a filter, a mask, a clip path, `position`, `z-index` and the rest of what `may_lift` and `declared_context` name
/// are not here.
static NON_LIFTING_KEYS: std::sync::LazyLock<Vec<&'static str>> = std::sync::LazyLock::new(|| {
    PAINT_KEYS.iter().chain(TIMING_KEYS.iter()).chain(INERT_KEYS.iter()).copied().collect()
});

/// Whether the `hover` refinement of `style` only changes how the element paints. The element
/// has to be in `tree` for the custom properties of its `var()` colours to be read.
pub(crate) fn hover_paints_only(tree: &RetainedTree, id: u64, style: &StyleDesc) -> bool {
    let states = PointerStates { hovered: true, ..Default::default() };
    paints_only(style, states) && vars_paint_only(tree, id, style, states)
}

/// Whether the `hasHover` refinement of `style` (`:has(:hover)`) only changes how the element paints.
pub(crate) fn has_hover_paints_only(tree: &RetainedTree, id: u64, style: &StyleDesc) -> bool {
    let states = PointerStates { has_hovered: true, ..Default::default() };
    paints_only(style, states) && vars_paint_only(tree, id, style, states)
}

/// Whether the colours a state gives through `var()` resolve, against the custom properties of the element, to a pair
/// that only paints: the rules a literal pair passes, which the styles alone (`paints_only`) could not apply to text that
/// is not a colour yet. A style that holds no `var()` has nothing to resolve. One of an element whose custom properties
/// are not known (`hover_vars`) is not paint only.
fn vars_paint_only(tree: &RetainedTree, id: u64, style: &StyleDesc, states: PointerStates) -> bool {
    if !style.holds_var_declarations() {
        return true;
    }
    let Some(custom) = crate::events::hover_vars::custom_properties_of(tree, id) else {
        return false;
    };
    let (off, on) = (resolve_pointer_states(style, PointerStates::default()), resolve_pointer_states(style, states));
    if ![&off, &on].into_iter().all(|folded| crate::css::var_substitution::all_resolve(folded, &custom)) {
        return false;
    }
    // A `var()` in how a transition runs says nothing to the rules below, which read the same value in both states: that is
    // not a reason for a copy of the style per crossing (`holds_unknown_list` reads the held declarations as they are). The
    // two are compared with each other, so both are read as held or both resolved: an unresolved probe against a resolved
    // style differs in text that is no change.
    let only_timing = |folded: &StyleDesc| crate::css::var_substitution::resolves_only(folded, &TIMING_KEYS);
    let compared = if only_timing(&off) && only_timing(&on) {
        [off, on]
    } else {
        let resolved = |folded: StyleDesc| crate::css::var_substitution::resolve(&folded, &custom).map_or(folded, |resolved| *resolved);
        [resolved(off), resolved(on)]
    };
    transitions_stay_colours(&compared[0], &compared[1]) && differs_by_paint_only(&compared[0], &compared[1], false)
}

/// Whether an element declares a group or follows one (`groupHover`, `groupActive`, `groupFocusWithin`): the state of a
/// group reaches its followers through the build that reads it, and a root that holds one end of that and not the other
/// is not left unrecorded for a patch. A group is a frame built whole.
pub(crate) fn uses_groups(style: &StyleDesc) -> bool {
    style.declared_group().is_some()
        || style.group_hover.is_some()
        || style.group_active.is_some()
        || style.group_focus_within.is_some()
}

/// Whether an element might be lifted out of the root it is in, or lift what is in it: it is positioned, has a
/// `z-index`, an opacity below 1, a transform, a filter, a mask or a clip path, or paints in a layer of its own. A root
/// that lifts something is recorded as a root that hands it to the stacking context around, which a patch of the root
/// as one piece does not repeat, so the roots in it are not left unrecorded for one (see `Retain::can_be_patch_root`).
pub(crate) fn may_lift(style: &StyleDesc) -> bool {
    let set = |value: &Option<String>| value.as_deref().is_some_and(|value| !value.trim().eq_ignore_ascii_case("none"));
    style.position.as_deref().is_some_and(|position| !position.eq_ignore_ascii_case("static"))
        || style.z_index.is_some()
        || style.opacity.is_some_and(|opacity| opacity < 1.0)
        || style.animating_opacity
        || style.animating_transform
        || style.transform_in_motion
        || set(&style.transform)
        || set(&style.translate)
        || set(&style.rotate)
        || set(&style.scale)
        || set(&style.perspective)
        || set(&style.motion_transform)
        || style.x.is_some()
        || style.y.is_some()
        || set(&style.filter)
        || set(&style.backdrop_filter)
        || set(&style.mask)
        || set(&style.mask_image)
        || set(&style.clip_path)
        || style.content_visibility.is_some()
}

/// Whether a transition of the element (or of a state of it) can run on more than a colour: an opacity or a transform that it
/// runs lifts the element for as long as the run is current. The list is no reason to refuse a root, a run that is current is
/// (`Retain::can_be_patch_root`).
pub(crate) fn can_run_a_lift(style: &StyleDesc) -> bool {
    !crate::motion::transitions_only_colours(style)
}

/// Whether Motion (`motion`, `motionValues`, `layout`) can restyle the element in any way.
pub(crate) fn runs_motion(element: &RetainedElement) -> bool {
    let props = element.custom_props();
    ["motion", "motionValues", "layout"].into_iter().any(|key| props.contains_key(key))
}

/// Whether the style the build lays out for an element may be other than the one it declares by anything but a
/// hover that paints only: an animation, Motion (`motion`, `motionValues`, `layout`), a `var()` in a property
/// that is not in `NON_LIFTING_KEYS` (one in a state block too: `holds_var_declarations_beyond`, since what it resolves to is not
/// read before the build and could lift the element; a colour is checked against the custom properties when the hover
/// happens, `vars_paint_only`), an `@container` block, a block of a state other than `hover` and `hasHover` that can
/// restack the element (`state_restacks`: it declares a key beyond `NON_LIFTING_KEYS`, and it is a state the element is in or may be in), or a `hover` or `hasHover` that is
/// more than paint (`hover` is its `paint_hover_of`: an opacity that crosses 1, a transform, a size). It is taken from the
/// caller's memo, not computed here: folding the states clones the style. Only a paint-only hover is ignored, since it
/// never changes what an element lifts. A fold like the others can give the element an opacity, a
/// transform or a context that it does not declare, or take one away.
///
/// A transition list is not here: a list that names an opacity or a transform lifts nothing until a run of one is current,
/// which no declared style says (`can_run_a_lift`, and `Retain::can_be_patch_root` for the run that is). Nor is a `var()` in the
/// duration, the timing function, the delay or the behavior (`TIMING_KEYS`), which Tailwind's `transition` holds.
fn restyles_beyond_hover(
    tree: &RetainedTree,
    element: &RetainedElement,
    style: Option<&StyleDesc>,
    hover: Option<bool>,
    controls: &ControlStyles,
) -> bool {
    if runs_motion(element) {
        return true;
    }
    style.is_some_and(|style| {
        let declares_hover = style.hover.is_some() || style.has_hover.is_some();
        style.container_rules.is_some()
            || style.holds_var_declarations_beyond(&NON_LIFTING_KEYS)
            || (declares_hover && hover == Some(false))
            || crate::motion::declares_animation(style)
            || state_restacks(tree, element, style, controls)
    })
}

/// Whether a block of a state that is not a hover (`focus`, `focusVisible`, `active`, a group, `has*`, `disabled`, `enabled`) can
/// change what the element lifts or whether it forms a stacking context: it declares something beyond `NON_LIFTING_KEYS`
/// (`block_restacks`), and the element is or may be in the state.
///
/// `disabled` and `enabled` (and `hasDisabled`, `hasEnabled`) are read in the state the element is in, as the build reads them
/// (`ControlSource::states`): `disabled:opacity-50` on an enabled button restacks nothing, and on a disabled one it lifts as a
/// declared opacity does. That is sound because the state is a prop of the control (`disabled`, `formControl`), and a write to one
/// moves the `subtree_revision` of the element and of every element above it (`RetainedTree::set_custom_prop`), which the cached
/// scan of a subtree is keyed by, and is a frame that is not a paint patch (`Dirty::Layout`). The other states (a group, a focus, a
/// press) come from the pointer and the focus, which move no revision: they are judged as any. `hasDisabled` and `hasEnabled` read
/// the `ControlStyles` of the frame, which the build reads them from too and which walks up from the controls of the tree once: the
/// scan runs inside the build (`Retain::can_be_patch_root`), so a `ControlStyles` made for each call would walk it again for every
/// element that asks.
fn state_restacks(tree: &RetainedTree, element: &RetainedElement, style: &StyleDesc, controls: &ControlStyles) -> bool {
    crate::css::var_substitution::state_blocks(style).into_iter().any(|(key, block)| {
        let Some(block) = block else {
            return false;
        };
        if key == "hover" || key == "hasHover" || !block_restacks(block) {
            return false;
        }
        match key {
            "disabled" => element.control_disabled() == Some(true),
            "enabled" => element.control_disabled() == Some(false),
            "hasDisabled" => controls.has_disabled(tree, element.id),
            "hasEnabled" => controls.has_enabled(tree, element.id),
            _ => true,
        }
    })
}

/// Whether a block of a state declares something that could change what the element lifts or whether it forms a context: a
/// key beyond `NON_LIFTING_KEYS` (the typed fields of those keys are kept and the block is compared with them alone, so
/// a property this does not name counts), a block of a state in it that does, or a reset or a revert. A custom
/// property is no key beyond them (a `var()` that reads it is a declaration that `holds_var_declarations_beyond` judges by its
/// key, and a transform that reads one keeps its text, which `may_lift` reads from the base style).
fn block_restacks(block: &StyleDesc) -> bool {
    if block.reset.is_some() || block.revert.is_some() {
        return true;
    }
    let mut kept = StyleDesc::default();
    macro_rules! keep {
        ($($field:ident),+ $(,)?) => { $(kept.$field = block.$field.clone();)+ };
    }
    keep!(
        color, background_color, background, outline, outline_color, text_decoration_color, box_shadow, border, border_block,
        border_inline, border_color, border_top, border_right, border_bottom, border_left, border_top_color, border_right_color,
        border_bottom_color, border_left_color, outline_width, outline_style, outline_offset, cursor, pointer_events,
        transition_duration, transition_timing_function, transition_delay, transition_behavior, custom_properties,
        var_declarations, keeps_background, flex_or_grid_item, atomic_inline, measure_natural_width,
        hover, active, focus, focus_visible, focus_within, group_hover, group_active, group_focus_within, has_hover,
        has_active, has_focus, has_focus_visible, disabled, enabled, has_disabled, has_enabled,
    );
    kept != *block
        || crate::css::var_substitution::state_blocks(block).into_iter().any(|(_, nested)| nested.is_some_and(block_restacks))
}

/// [`may_lift`] for what the element might be lifted as in any state it is built in, not only the one it declares: it
/// lifts as declared, forms a stacking context as declared (a `transform-style`, a Motion transform key or a mask border
/// forms one and lifts at `z-index` 0, which `may_lift` does not name), or [`restyles_beyond_hover`] (a restyle other than a hover that paints
/// only and a state block that restacks nothing), which might give it any of those. What a scan of a patch root asks of an element below the root (`Retain::can_be_patch_root`).
pub(crate) fn may_lift_in_any_state(
    tree: &RetainedTree,
    element: &RetainedElement,
    hover: Option<bool>,
    colors: &ColorContext,
    lengths: &LengthContext,
    controls: &ControlStyles,
) -> bool {
    let style = element.style.as_deref();
    style.is_some_and(may_lift)
        || restyles_beyond_hover(tree, element, style, hover, controls)
        || style.is_some_and(|style| declared_context(style, colors, lengths))
}

/// Whether the element forms a stacking context in every state it is built in: it does as declared, and nothing but a
/// hover that paints only (which cannot change that), and no block of a state that restacks (`state_restacks`), restyles it
/// ([`restyles_beyond_hover`]). Not a flex or grid item with a `z-index`
/// alone: the scan does not know whether it is one, so it counts it as forming none, the safe side for a root that
/// is refused when something is lifted out of it.
pub(crate) fn forms_context_in_every_state(
    tree: &RetainedTree,
    element: &RetainedElement,
    hover: Option<bool>,
    colors: &ColorContext,
    lengths: &LengthContext,
    controls: &ControlStyles,
) -> bool {
    let style = element.style.as_deref();
    !restyles_beyond_hover(tree, element, style, hover, controls) && style.is_some_and(|style| declared_context(style, colors, lengths))
}

fn declared_context(style: &StyleDesc, colors: &ColorContext, lengths: &LengthContext) -> bool {
    let resolved = crate::resolved_style::Resolved::of_style(style, colors, lengths);
    crate::layout::stacking::creates_context(&resolved, false)
}

/// Whether an element has a size that an intrinsic keyword gives (`min-content`, `max-content`, `fit-content`, `content`):
/// its box is measured under another style than its own and asked for again, and a retained root that holds one is laid
/// out again by every frame unless the box is a root of its own, so it is not left unrecorded for a patch.
pub(crate) fn has_intrinsic_size(style: &StyleDesc) -> bool {
    use crate::style::DimensionValue;
    [&style.width, &style.height, &style.min_width, &style.min_height, &style.max_width, &style.max_height, &style.flex_basis]
        .into_iter()
        .any(|size| matches!(size, Some(DimensionValue::Intrinsic(_))))
}

/// Whether a style declares anything a hover of its element could restyle by paint alone, and
/// nothing a hover would restyle otherwise. The flag a build gives its element for a root that
/// holds it to be patchable ahead of the hover: it says nothing of which hover happens.
pub(crate) fn paint_hover_of(style: &StyleDesc) -> bool {
    let declares = style.hover.is_some() || style.has_hover.is_some();
    if !declares || style.container_rules.is_some() || uses_groups(style) {
        return false;
    }
    let refinement = |declared: bool, states: PointerStates| !declared || paints_only(style, states);
    refinement(style.hover.is_some(), PointerStates { hovered: true, ..Default::default() })
        && refinement(style.has_hover.is_some(), PointerStates { has_hovered: true, ..Default::default() })
}

/// Whether a commit that restyles an element from `old` to `new`, a change that only paints
/// (`StyleDesc::differs_only_in_paint`), is one a patch frame can follow: the roots that hold the
/// element are built again and their primitives are written over the frame shown
/// (`docs/fork/patch-frames.md`, "Commit patches").
///
/// The comparison is a hover's (`differs_by_paint_only`) made on the style the element resolves to
/// without a state and with each state that either declares: whichever state the element is in when
/// the patch is built, what it paints differs in values and not in operations. The background quad
/// is kept in both or in neither (`StyleDesc::keeps_background_quad`), so a background that appears
/// is a quad that was already there. A transition that the change starts on more than a colour, a group
/// and a `@container` rule are a frame built whole, as for a hover.
pub(crate) fn restyle_paints_of(old: &StyleDesc, new: &StyleDesc) -> bool {
    if old.container_rules.is_some()
        || new.container_rules.is_some()
        || uses_groups(old)
        || uses_groups(new)
        || old.keeps_background_quad() != new.keeps_background_quad()
    {
        return false;
    }
    declared_states(old, new).into_iter().all(|states| {
        let (off, on) = (resolve_pointer_states(old, states), resolve_pointer_states(new, states));
        transitions_stay_colours(&off, &on) && differs_by_paint_only(&off, &on, false)
    })
}

/// No state, and each state that `old` or `new` has a refinement of, as the element can be in it.
/// The group states are not here: a style that follows or declares one is not strict.
fn declared_states(old: &StyleDesc, new: &StyleDesc) -> Vec<PointerStates> {
    let mut states = vec![PointerStates::default()];
    macro_rules! declared {
        ($($field:ident => $state:ident),+ $(,)?) => {
            $(
                if old.$field.is_some() || new.$field.is_some() {
                    states.push(PointerStates { $state: true, ..Default::default() });
                }
            )+
        };
    }
    declared!(
        hover => hovered,
        active => active,
        has_hover => has_hovered,
        has_active => has_active,
        has_focus => has_focused,
        disabled => disabled,
        enabled => enabled,
        has_disabled => has_disabled,
        has_enabled => has_enabled,
        focus => focused,
        focus_within => focus_within,
        has_focus_visible => has_focus_visible,
        focus_visible => focus_visible,
    );
    states
}

fn paints_only(style: &StyleDesc, states: PointerStates) -> bool {
    let off = resolve_pointer_states(style, PointerStates::default());
    let on = resolve_pointer_states(style, states);
    transitions_stay_colours(&off, &on) && differs_by_paint_only(&off, &on, true)
}

/// Whether what the change from `off` to `on` starts is a transition of colours, or none: a transition
/// starts for a property whose computed value changed and which the list matches, so a list that names
/// more than colours (Tailwind's `transition`, `all`) is no reason when only colours change. One that
/// the change starts is one a patch frame draws: the patch builds the root, which starts the
/// transition, and the ticks that follow build it again while it runs (`Retain::land_patch`). A run of
/// an opacity, a transform or a shadow starts as a frame that re-layers or paints another operation,
/// and a size or a position is no paint.
///
/// A `color` that changes starts no transition below the element that is not a colour's: a descendant that inherits
/// it starts none of its own (`a_parents_new_colour_is_not_a_change_of_an_unset_color`), and a browser starts a run of
/// `color` there, so no element below is asked.
fn transitions_stay_colours(off: &StyleDesc, on: &StyleDesc) -> bool {
    let changed = changed_non_colours(off, on);
    crate::motion::transitions_start_only_colours(off, &changed) && crate::motion::transitions_start_only_colours(on, &changed)
}

/// The properties that are not colours which `differs_by_paint_only` lets `on` set otherwise than `off`
/// does (the colours are left out: a colour is never a reason for a transition to be more than a colour's).
/// A shadow that a `var()` gives is changed when its declaration is.
fn changed_non_colours(off: &StyleDesc, on: &StyleDesc) -> Vec<crate::motion::AnimProp> {
    use crate::css::var_substitution::held_for;
    let mut changed = Vec::new();
    if off.opacity != on.opacity {
        changed.push(crate::motion::AnimProp::Opacity);
    }
    if off.box_shadow != on.box_shadow || held_for(off, "boxShadow") != held_for(on, "boxShadow") {
        changed.push(crate::motion::AnimProp::BoxShadow);
    }
    changed
}

/// Whether `on` is `off` with some paint properties set otherwise. With `held` the colours that a `var()` gives
/// (`PAINT_KEYS`, held as text until the element is built) may differ too, when every other declaration of that kind is
/// the same in both: what the text resolves to is for `vars_paint_only` to say.
fn differs_by_paint_only(off: &StyleDesc, on: &StyleDesc, held: bool) -> bool {
    if !opacity_keeps_layer(off.opacity, on.opacity)
        || !colours_keep_visibility(off, on)
        || !shadow_keeps_geometry(off, on)
        || !background_is_colour(off)
        || !background_is_colour(on)
        || !border_keeps_boxes(off, on)
        || !outline_keeps_box(off, on)
    {
        return false;
    }
    let mut probe = off.clone();
    if held
        && crate::css::var_substitution::held_outside(off, &PAINT_KEYS) == crate::css::var_substitution::held_outside(on, &PAINT_KEYS)
    {
        probe.var_declarations = on.var_declarations.clone();
    }
    probe.background_color = on.background_color.clone();
    probe.background = on.background.clone();
    probe.color = on.color.clone();
    probe.opacity = on.opacity;
    probe.box_shadow = on.box_shadow.clone();
    probe.outline_color = on.outline_color.clone();
    probe.outline = on.outline.clone();
    probe.text_decoration_color = on.text_decoration_color.clone();
    copy_borders(&mut probe, on);
    probe == *on
}

fn copy_borders(probe: &mut StyleDesc, from: &StyleDesc) {
    macro_rules! copy_borders {
        ($($field:ident),+) => { $(probe.$field = from.$field.clone();)+ };
    }
    copy_borders!(
        border, border_block, border_inline, border_top, border_right, border_bottom, border_left, border_color,
        border_top_color, border_right_color, border_bottom_color, border_left_color, border_width,
        border_top_width, border_right_width, border_bottom_width, border_left_width, border_style,
        border_top_style, border_right_style, border_bottom_style, border_left_style
    );
}

/// Whether `on` has other borders than `off`, in any spelling and for any part of one: a colour, a width, a style, or a
/// declaration a `var()` holds as text.
fn borders_differ(off: &StyleDesc, on: &StyleDesc) -> bool {
    let mut probe = off.clone();
    copy_borders(&mut probe, on);
    probe != *off || held(off, "border") != held(on, "border")
}

/// Whether `on` has another text colour than `off`, written as a colour or held by a `var()`.
fn text_colour_differs(off: &StyleDesc, on: &StyleDesc) -> bool {
    off.color != on.color || held(off, "color") != held(on, "color")
}

fn held<'a>(style: &'a StyleDesc, property: &str) -> Vec<&'a crate::css::var_substitution::VarDeclaration> {
    style.var_declarations.as_deref().unwrap_or_default().iter().filter(|held| held.key().starts_with(property)).collect()
}

/// Whether the borders the table paints for the part `id` differ between `off` and `on`: the part declares others, or a
/// text colour that they, or the borders of a part below it, follow (`currentColor`).
fn changes_collapsed_borders(tree: &RetainedTree, id: u64, off: &StyleDesc, on: &StyleDesc) -> bool {
    borders_differ(off, on) || (text_colour_differs(off, on) && crate::layout::collapsed_build::borders_follow_color(tree, id))
}

/// Whether the hover (`states`) of the element `id` gives it other borders, and the element is a part of a table with
/// collapsed borders. The table paints those, over its cells, so a patch that builds the part again does not repaint them:
/// the hover is a frame built whole, which builds the table with the colours its parts are painted with.
pub(crate) fn hover_restyles_collapsed_borders(tree: &RetainedTree, id: u64, style: &StyleDesc, states: PointerStates) -> bool {
    tree.resolved.borrow().borders_of(id).is_some()
        && changes_collapsed_borders(tree, id, &resolve_pointer_states(style, PointerStates::default()), &resolve_pointer_states(style, states))
}

/// [`hover_restyles_collapsed_borders`] for a commit that restyles the element `id` from `old` to `new`, in the states
/// either declares.
pub(crate) fn restyle_changes_collapsed_borders(tree: &RetainedTree, id: u64, old: &StyleDesc, new: &StyleDesc) -> bool {
    tree.resolved.borrow().borders_of(id).is_some()
        && declared_states(old, new)
            .into_iter()
            .any(|states| changes_collapsed_borders(tree, id, &resolve_pointer_states(old, states), &resolve_pointer_states(new, states)))
}

/// A value below 1 makes the element a layer of its own, so crossing 1 changes what is painted
/// in kind, not in value.
fn opacity_keeps_layer(off: Option<f64>, on: Option<f64>) -> bool {
    let layer = |opacity: Option<f64>| opacity.is_some_and(|opacity| opacity < 1.0);
    layer(off) == layer(on)
}

/// Whether `value` paints anything: a colour with some alpha. None for one that does not resolve
/// (a `var()`), which only an equal one is.
fn paints(value: Option<&str>) -> Option<bool> {
    match value {
        None => Some(false),
        Some(value) => ColorContext::root(Scheme::Light).resolve(value).map(|colour| colour.a > 0.0),
    }
}

/// Whether the colour of a property is visible in both styles or in neither, or is written the
/// same way. A glyph and a shadow of a transparent colour are not painted either.
fn same_visibility(off: Option<&str>, on: Option<&str>) -> bool {
    match (paints(off), paints(on)) {
        (Some(off), Some(on)) => off == on,
        _ => off == on,
    }
}

fn colours_keep_visibility(off: &StyleDesc, on: &StyleDesc) -> bool {
    let colour = |style: &StyleDesc| match &style.background {
        Some(BackgroundValue::Color(colour)) => Some(colour.clone()),
        _ => style.background_color.clone(),
    };
    let (off_background, on_background) = (colour(off), colour(on));
    // A text with no colour of its own inherits one, which paints.
    let text = |style: &StyleDesc| style.color.clone().unwrap_or_else(|| "black".to_owned());
    (background_quad_kept(off, on, off_background.as_deref(), on_background.as_deref())
        || same_visibility(off_background.as_deref(), on_background.as_deref()))
        && same_visibility(Some(&text(off)), Some(&text(on)))
        && same_visibility(off.outline_color.as_deref(), on.outline_color.as_deref())
        && same_visibility(
            off.outline.as_ref().map(|outline| outline.color.as_str()),
            on.outline.as_ref().map(|outline| outline.color.as_str()),
        )
        && same_visibility(off.text_decoration_color.as_deref(), on.text_decoration_color.as_deref())
        && borders_keep_visibility(off, on)
        && shadows_keep_visibility(off, on)
}

/// Whether the background quad is painted in both styles whatever the colours are: the element keeps it
/// (`StyleDesc::keeps_background_quad`), so one that has no colour, or a transparent one, still paints a
/// quad that a colour is written over. Both colours have to be plain ones that resolve, and the colour
/// confined to no box (`background-clip: text` makes it a layer of its own).
fn background_quad_kept(off: &StyleDesc, on: &StyleDesc, off_colour: Option<&str>, on_colour: Option<&str>) -> bool {
    off.keeps_background
        && on.keeps_background
        && off.background_clip.is_none()
        && on.background_clip.is_none()
        && paints(off_colour).is_some()
        && paints(on_colour).is_some()
}

fn borders_keep_visibility(off: &StyleDesc, on: &StyleDesc) -> bool {
    let colors = ColorContext::root(Scheme::Light);
    let lengths = LengthContext::initial(0.0, 0.0);
    let (off, on) = (
        crate::css::border::sides(off, &colors, &lengths),
        crate::css::border::sides(on, &colors, &lengths),
    );
    // A side with no width or no line paints nothing whatever its colour is.
    let drawn = |side: &crate::css::border::SideBorder| f32::from(side.width) > 0.0 && side.style != crate::css::border::LineStyle::None;
    off.iter().zip(&on).all(|(off, on)| {
        let (off_drawn, on_drawn) = (drawn(off), drawn(on));
        off_drawn == on_drawn && (!off_drawn || off.color.is_transparent() == on.color.is_transparent())
    })
}

fn shadows_keep_visibility(off: &StyleDesc, on: &StyleDesc) -> bool {
    match (&off.box_shadow, &on.box_shadow) {
        (Some(off), Some(on)) => off
            .as_slice()
            .iter()
            .zip(on.as_slice())
            .all(|(off, on)| same_visibility(Some(&off.color), Some(&on.color))),
        _ => true,
    }
}

fn background_is_colour(style: &StyleDesc) -> bool {
    matches!(style.background, None | Some(BackgroundValue::Color(_)))
}

/// A shadow with the same layers, offsets, blurs, spreads and insets.
fn shadow_keeps_geometry(off: &StyleDesc, on: &StyleDesc) -> bool {
    match (&off.box_shadow, &on.box_shadow) {
        (None, None) => true,
        (Some(off), Some(on)) => {
            let (off, on) = (off.as_slice(), on.as_slice());
            off.len() == on.len()
                && off.iter().zip(on).all(|(off, on)| {
                    off.offset_x == on.offset_x
                        && off.offset_y == on.offset_y
                        && off.blur_radius == on.blur_radius
                        && off.spread_radius == on.spread_radius
                        && off.inset == on.inset
                })
        }
        _ => false,
    }
}

/// The border of every side keeps its style and its width.
fn border_keeps_boxes(off: &StyleDesc, on: &StyleDesc) -> bool {
    let colors = ColorContext::root(Scheme::Light);
    let lengths = LengthContext::initial(0.0, 0.0);
    let (off, on) = (
        crate::css::border::sides(off, &colors, &lengths),
        crate::css::border::sides(on, &colors, &lengths),
    );
    off.iter().zip(&on).all(|(off, on)| off.style == on.style && off.width == on.width)
}

fn outline_keeps_box(off: &StyleDesc, on: &StyleDesc) -> bool {
    match (&off.outline, &on.outline) {
        (Some(off), Some(on)) => off.width == on.width && off.style == on.style,
        (None, None) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::StyleDesc;

    fn tree_of(style: StyleDesc) -> (RetainedTree, u64) {
        let mut tree = RetainedTree::new();
        tree.create_element(1, "div".to_string());
        tree.set_root(1);
        tree.set_style_desc(1, style);
        (tree, 1)
    }

    fn style(json: &str) -> StyleDesc {
        serde_json::from_str(json).unwrap()
    }

    fn hover_paints(json: &str) -> bool {
        let style = style(json);
        let (tree, id) = tree_of(style.clone());
        hover_paints_only(&tree, id, &style)
    }

    #[test]
    fn a_colour_or_a_shadow_colour_is_paint() {
        assert!(hover_paints(r##"{"backgroundColor":"#fff","hover":{"backgroundColor":"#eee"}}"##));
        assert!(hover_paints(r##"{"background":"#fff","hover":{"background":"#eee"}}"##));
        assert!(hover_paints(r##"{"hover":{"color":"red"}}"##));
        assert!(hover_paints(r##"{"outlineColor":"red","textDecorationColor":"red","hover":{"outlineColor":"blue","textDecorationColor":"green"}}"##));
        assert!(hover_paints(r##"{"boxShadow":"0 1px 2px #000","hover":{"boxShadow":"0 1px 2px #f00"}}"##));
        assert!(hover_paints(r##"{"opacity":0.5,"hover":{"opacity":0.8}}"##));
    }

    #[test]
    fn a_border_colour_is_paint_on_every_side_and_every_spelling() {
        let base = r##""borderBottom":"1px solid #f4f4f5""##;
        assert!(hover_paints(&format!(r##"{{{base},"hover":{{"borderBottomColor":"red"}}}}"##)));
        assert!(hover_paints(&format!(r##"{{{base},"hover":{{"borderColor":"red"}}}}"##)));
        assert!(hover_paints(&format!(r##"{{{base},"hover":{{"borderBottom":"1px solid red"}}}}"##)));
        assert!(hover_paints(r##"{"border":"2px solid #000","hover":{"border":"2px solid #f00"}}"##));
    }

    #[test]
    fn a_width_or_a_style_of_a_border_is_not() {
        assert!(!hover_paints(r##"{"borderBottom":"1px solid red","hover":{"borderBottom":"2px solid red"}}"##));
        assert!(!hover_paints(r##"{"border":"1px solid red","hover":{"borderStyle":"dashed"}}"##));
        assert!(!hover_paints(r##"{"hover":{"border":"1px solid red"}}"##), "a border that appears takes room");
    }

    /// Whether the hover of `json` gives a part of a collapsed table (an element with a border record) other borders. The
    /// record is the one a build of the part writes: its borders follow the text colour when the style paints one of them
    /// with `currentColor`.
    fn hover_restyles_a_collapsed_part(json: &str, part_of_a_collapsed_table: bool) -> bool {
        let style = style(json);
        let (tree, id) = tree_of(style.clone());
        if part_of_a_collapsed_table {
            let colors = ColorContext::root(Scheme::Light);
            let lengths = LengthContext::initial(0.0, 0.0);
            let mut sides = None;
            let following = colors.would_read(|| sides = Some(crate::css::border::sides(&style, &colors, &lengths)));
            tree.resolved.borrow_mut().record_borders(id, sides.unwrap(), following);
        }
        hover_restyles_collapsed_borders(&tree, id, &style, PointerStates { hovered: true, ..Default::default() })
    }

    #[test]
    fn a_hover_that_changes_a_border_of_a_part_of_a_collapsed_table_is_not_a_patch_of_the_part() {
        let base = r##""borderBottom":"1px solid #f4f4f5""##;
        for (what, refinement) in [
            ("a colour", r##""borderBottomColor":"red""##),
            ("a shorthand", r##""borderBottom":"1px solid red""##),
            ("a width", r##""borderBottom":"2px solid #f4f4f5""##),
            ("a style", r##""borderBottomStyle":"dashed""##),
        ] {
            let json = format!(r##"{{{base},"backgroundColor":"#fff","hover":{{{refinement}}}}}"##);
            assert!(hover_restyles_a_collapsed_part(&json, true), "{what}");
            assert!(!hover_restyles_a_collapsed_part(&json, false), "{what} on an element no collapsed table paints");
        }
        let background = format!(r##"{{{base},"backgroundColor":"#fff","hover":{{"backgroundColor":"#eee"}}}}"##);
        assert!(!hover_restyles_a_collapsed_part(&background, true), "a background leaves the part a patch");
    }

    #[test]
    fn a_hover_that_changes_the_text_colour_is_a_border_change_for_a_part_whose_borders_follow_it() {
        let follows = r##"{"borderBottom":"1px solid","backgroundColor":"#fff","hover":{"color":"blue"}}"##;
        assert!(hover_restyles_a_collapsed_part(follows, true), "the borders are the text colour");
        assert!(!hover_restyles_a_collapsed_part(follows, false), "an element no collapsed table paints");
        let own = r##"{"borderBottom":"1px solid red","backgroundColor":"#fff","hover":{"color":"blue"}}"##;
        assert!(!hover_restyles_a_collapsed_part(own, true), "the borders have colours of their own");
        let held = r##"{"borderBottom":"1px solid","hover":{"color":"var(--tint)"}}"##;
        assert!(hover_restyles_a_collapsed_part(held, true), "a colour a var() holds");
        let held_own = r##"{"borderBottom":"1px solid red","hover":{"color":"var(--tint)"}}"##;
        assert!(!hover_restyles_a_collapsed_part(held_own, true), "a var() colour that no border follows");
    }

    #[test]
    fn a_border_colour_that_wins_over_the_shorthand_is_not_a_border_that_follows_the_text_colour() {
        let preflight = r##"{"border":"0 solid","borderBottomWidth":"1px","borderColor":"#e5e7eb","hover":{"color":"blue"}}"##;
        assert!(!hover_restyles_a_collapsed_part(preflight, true), "a Tailwind v4 preflight under a border colour");
        let none = r##"{"border":"0 solid","borderBottomWidth":"1px","hover":{"color":"blue"}}"##;
        assert!(hover_restyles_a_collapsed_part(none, true), "with no colour of its own");
    }

    #[test]
    fn layout_font_transform_and_cursor_are_not() {
        for refinement in [
            r##""padding":4"##,
            r##""width":10"##,
            r##""fontWeight":700"##,
            r##""fontSize":20"##,
            r##""transform":"scale(1.1)""##,
            r##""cursor":"pointer""##,
            r##""display":"none""##,
            r##""gap":4"##,
            r##""backgroundImage":"linear-gradient(red, blue)""##,
            r##""zIndex":3"##,
        ] {
            assert!(!hover_paints(&format!(r##"{{"backgroundColor":"#fff","hover":{{"backgroundColor":"#eee",{refinement}}}}}"##)), "{refinement}");
        }
    }

    #[test]
    fn a_hover_that_sets_a_property_to_the_value_it_has_changes_nothing_else() {
        assert!(hover_paints(r##"{"padding":4,"backgroundColor":"#fff","hover":{"padding":4,"backgroundColor":"#eee"}}"##));
    }

    #[test]
    fn a_shadow_that_moves_or_a_layer_that_appears_is_not() {
        assert!(!hover_paints(r##"{"boxShadow":"0 1px 2px #000","hover":{"boxShadow":"0 2px 2px #000"}}"##));
        assert!(!hover_paints(r##"{"boxShadow":"0 1px 2px #000","hover":{"boxShadow":"0 1px 2px #000, 0 0 4px #f00"}}"##));
        assert!(!hover_paints(r##"{"hover":{"boxShadow":"0 1px 2px #000"}}"##), "a shadow that appears is a primitive more");
    }

    #[test]
    fn an_opacity_that_crosses_one_changes_the_layer() {
        assert!(!hover_paints(r##"{"hover":{"opacity":0.5}}"##));
        assert!(!hover_paints(r##"{"opacity":0.5,"hover":{"opacity":1}}"##));
        assert!(hover_paints(r##"{"hover":{"opacity":1}}"##));
    }

    #[test]
    fn a_transition_of_colours_is_paint_because_a_patch_runs_it() {
        assert!(hover_paints(r##"{"backgroundColor":"#fff","transition":"background-color 150ms","hover":{"backgroundColor":"#eee"}}"##));
        assert!(hover_paints(r##"{"backgroundColor":"#fff","transition":"color 1s, background-color 1s, border-color 1s","hover":{"backgroundColor":"#eee","color":"red"}}"##));
        assert!(hover_paints(r##"{"backgroundColor":"#fff","transition":"none","hover":{"backgroundColor":"#eee"}}"##));
        // A hover that sets a transition of its own differs in more than paint, as any property this module does not list.
        assert!(!hover_paints(
            r##"{"backgroundColor":"#fff","transitionProperty":"background-color","hover":{"backgroundColor":"#eee","transitionDuration":"1s"}}"##
        ));
        assert!(!hover_paints(r##"{"backgroundColor":"#fff","hover":{"backgroundColor":"#eee","transition":"background-color 1s"}}"##));
        assert!(hover_paints(r##"{"hasHover":{"backgroundColor":"#eee"},"backgroundColor":"#fff","transition":"background-color 1s"}"##));
    }

    #[test]
    fn a_transition_the_hover_starts_on_more_than_a_colour_is_not() {
        for (transition, change) in [
            (r##""transition":"opacity 150ms""##, r##""opacity":0.8"##),
            (r##""transition":"all 150ms""##, r##""opacity":0.8"##),
            (r##""transition":"background-color 150ms, opacity 1s""##, r##""opacity":0.8"##),
            (r##""transitionDuration":"1s""##, r##""opacity":0.8"##),
            (r##""transition":"var(--t)""##, r##""opacity":0.8"##),
            (r##""transition":"box-shadow 1s""##, r##""boxShadow":"0 1px 2px #f00""##),
            (r##""transition":"all 1s""##, r##""boxShadow":"0 1px 2px #f00""##),
        ] {
            let base = r##""backgroundColor":"#fff","opacity":0.5,"boxShadow":"0 1px 2px #000""##;
            assert!(
                !hover_paints(&format!(r##"{{{base},{transition},"hover":{{{change}}}}}"##)),
                "{transition} {change}"
            );
        }
        // What the hover sets itself is another list than the one the element had.
        for transition in [r##""transition":"all 150ms""##, r##""transition":"opacity 150ms""##, r##""transition":"var(--t)""##] {
            assert!(
                !hover_paints(&format!(r##"{{"backgroundColor":"#fff","hover":{{"backgroundColor":"#eee",{transition}}}}}"##)),
                "in the refinement: {transition}"
            );
        }
    }

    #[test]
    fn a_list_that_names_more_than_colours_starts_nothing_when_only_colours_change() {
        for transition in [
            r##""transition":"all 150ms""##,
            r##""transition":"opacity 150ms""##,
            r##""transition":"background-color 150ms, transform 1s""##,
            r##""transition":"width 1s""##,
            r##""transitionDuration":"1s""##,
            r##""transition":"var(--t)""##,
            r##""transition":"box-shadow 1s, opacity 1s""##,
        ] {
            let tailwind = r##""transitionProperty":"color, background-color, opacity, box-shadow, transform, filter""##;
            for list in [transition, tailwind] {
                let json = format!(r##"{{"--t":"all 1s","--d":"1s","backgroundColor":"#fff",{list},"hover":{{"backgroundColor":"#eee","color":"red"}}}}"##);
                let style = crate::css::var_substitution::parse(json.as_bytes()).unwrap();
                let (tree, id) = tree_of(style.clone());
                assert!(hover_paints_only(&tree, id, &style), "{list}");
            }
        }
    }

    #[test]
    fn a_shadow_colour_is_a_change_of_box_shadow_to_a_list_that_names_it() {
        let shadow = r##""boxShadow":"0 1px 2px #000""##;
        let hover = r##""hover":{"boxShadow":"0 1px 2px #f00"}"##;
        assert!(!hover_paints(&format!(r##"{{{shadow},"transition":"box-shadow 1s",{hover}}}"##)));
        assert!(!hover_paints(&format!(r##"{{{shadow},"transition":"all 1s",{hover}}}"##)));
        assert!(hover_paints(&format!(r##"{{{shadow},"transition":"background-color 1s",{hover}}}"##)), "nothing the hover changes is named");
        assert!(hover_paints(&format!(r##"{{{shadow},"transition":"opacity 1s",{hover}}}"##)));
        // A shadow that the hover leaves as it is is not a change, so a list that names it starts nothing.
        assert!(hover_paints(&format!(r##"{{{shadow},"transition":"all 1s","backgroundColor":"#fff","hover":{{"backgroundColor":"#eee"}}}}"##)));
    }

    #[test]
    fn a_shadow_that_a_var_gives_is_a_change_of_box_shadow_when_its_declaration_differs() {
        let theme = r##""--a":"0 1px 2px #000","--b":"0 1px 2px #f00""##;
        let held = |json: &str| held_hover_paints(json);
        assert!(!held(&format!(r##"{{{theme},"boxShadow":"var(--a)","transition":"box-shadow 1s","hover":{{"boxShadow":"var(--b)"}}}}"##)));
        assert!(held(&format!(r##"{{{theme},"boxShadow":"var(--a)","transition":"background-color 1s","hover":{{"boxShadow":"var(--b)"}}}}"##)));
        assert!(held(&format!(
            r##"{{{theme},"boxShadow":"var(--a)","backgroundColor":"#fff","transition":"all 1s","hover":{{"backgroundColor":"#eee"}}}}"##
        )));
    }

    #[test]
    fn tailwinds_transition_colors_is_a_transition_of_colours() {
        let list = "color, background-color, border-color, outline-color, text-decoration-color, fill, stroke, --tw-gradient-from, --tw-gradient-via, --tw-gradient-to";
        let held = |json: &str| {
            let style = crate::css::var_substitution::parse(json.as_bytes()).unwrap();
            let (tree, id) = tree_of(style.clone());
            hover_paints_only(&tree, id, &style)
        };
        let v4 = format!(
            r##"{{"--default-transition-timing-function":"ease","--default-transition-duration":"150ms","color":"#fff","backgroundColor":"#223344","transitionProperty":"{list}","transitionTimingFunction":"var(--tw-ease, var(--default-transition-timing-function))","transitionDuration":"var(--tw-duration, var(--default-transition-duration))","hover":{{"color":"red","backgroundColor":"#eee"}}}}"##
        );
        assert!(held(&v4), "v4, with a duration and a timing function that are var()");
        assert!(hover_paints(&format!(
            r##"{{"color":"#fff","backgroundColor":"#223344","transitionProperty":"{list}","transitionDuration":"150ms","hover":{{"color":"red","backgroundColor":"#eee"}}}}"##
        )));
        // A list that is not known, or names more than colours, starts nothing on a hover of colours, but a change of an opacity may start it.
        assert!(held(r##"{"--d":"1s","backgroundColor":"#223344","transitionDuration":"var(--d)","hover":{"backgroundColor":"#eee"}}"##));
        assert!(held(r##"{"--p":"color, width","backgroundColor":"#223344","transitionProperty":"var(--p)","transitionDuration":"1s","hover":{"backgroundColor":"#eee"}}"##));
        assert!(held(&format!(
            r##"{{"backgroundColor":"#223344","transitionProperty":"{list}, width","transitionDuration":"1s","hover":{{"backgroundColor":"#eee"}}}}"##
        )));
        assert!(!held(r##"{"--d":"1s","opacity":0.5,"transitionDuration":"var(--d)","hover":{"opacity":0.8}}"##));
        assert!(!held(r##"{"--p":"color, width","opacity":0.5,"transitionProperty":"var(--p)","transitionDuration":"1s","hover":{"opacity":0.8}}"##));
    }

    #[test]
    fn a_var_in_how_a_transition_runs_makes_no_copy_of_the_style_at_a_hover() {
        let clones = |json: &str| {
            let style = crate::css::var_substitution::parse(json.as_bytes()).unwrap();
            let page = tree_of(style.clone());
            crate::perf_counters::reset();
            assert!(hover_paints_only(&page.0, page.1, &style), "{json}");
            crate::perf_counters::snapshot().style_desc_clones
        };
        let theme = r##""--d":"150ms","--e":"ease","--blue":"#3b82f6","--red":"#ef4444""##;
        let literal = clones(&format!(
            r##"{{{theme},"backgroundColor":"#223344","transitionProperty":"background-color","transitionDuration":"150ms","transitionTimingFunction":"ease","hover":{{"backgroundColor":"#eee"}}}}"##
        ));
        let timing = clones(&format!(
            r##"{{{theme},"backgroundColor":"#223344","transitionProperty":"background-color","transitionDuration":"var(--d)","transitionTimingFunction":"var(--e)","hover":{{"backgroundColor":"#eee"}}}}"##
        ));
        // The one copy more is the probe `differs_by_paint_only` compares with, which the literal style never reaches.
        assert_eq!(timing, literal + 1, "a `var()` in a duration or a timing function is read as it is held");
        // A colour that a `var()` gives is still resolved, which is a copy.
        let colour = clones(&format!(
            r##"{{{theme},"backgroundColor":"var(--blue)","transitionProperty":"background-color","transitionDuration":"var(--d)","hover":{{"backgroundColor":"var(--red)"}}}}"##
        ));
        assert!(colour > timing, "{colour} against {timing}");
    }

    #[test]
    fn a_var_colour_in_one_state_only_is_paint_with_timing_vars_in_the_other() {
        let theme = r##""--d":"150ms","--e":"ease","--blue":"#3b82f6""##;
        let timing = r##""transitionProperty":"background-color, color","transitionDuration":"var(--d)","transitionTimingFunction":"var(--e)""##;
        // Tailwind v4 `transition-colors hover:bg-…`: nothing painted at rest, a `var()` colour on hover.
        assert!(held_hover_paints(&format!(r##"{{{theme},{timing},"hover":{{"backgroundColor":"var(--blue)"}}}}"##)));
        // The other way round: a `var()` colour at rest, a literal on hover.
        assert!(held_hover_paints(&format!(r##"{{{theme},{timing},"backgroundColor":"var(--blue)","hover":{{"backgroundColor":"#eee"}}}}"##)));
        // A hover that is more than paint stays refused.
        assert!(!held_hover_paints(&format!(r##"{{{theme},{timing},"hover":{{"backgroundColor":"var(--blue)","padding":4}}}}"##)));
    }

    #[test]
    fn a_colour_an_icon_below_inherits_is_paint_only_under_a_transition_of_fill() {
        let parent = style(r##"{"color":"blue","hover":{"color":"red"}}"##);
        let (tree, id) = with_child(parent.clone(), style(r##"{"transitionProperty":"color, fill, stroke","transitionDuration":"1s"}"##));
        assert!(hover_paints_only(&tree, id, &parent));
        let (tree, id) = with_child(parent.clone(), style(r##"{"transitionProperty":"fill, stroke-width","transitionDuration":"1s"}"##));
        assert!(hover_paints_only(&tree, id, &parent), "a hover starts no transition of a stroke width");
    }

    #[test]
    fn a_transition_of_a_paint_does_not_make_an_element_restyle_beyond_a_hover() {
        let (tree, id) = tree_of(style(
            r##"{"backgroundColor":"#fff","transitionProperty":"fill, stroke, --tw-gradient-to","transitionDuration":"1s","hover":{"backgroundColor":"#eee"}}"##,
        ));
        let element = &tree.elements[&id];
        let hover = element.style.as_deref().map(paint_hover_of);
        let (colors, lengths) = (ColorContext::root(Scheme::Light), LengthContext::initial(0.0, 0.0));
        assert!(!may_lift_in_any_state(&tree, element, hover, &colors, &lengths, &Default::default()));
    }

    fn held_hover_paints(json: &str) -> bool {
        let style = crate::css::var_substitution::parse(json.as_bytes()).unwrap();
        let (tree, id) = tree_of(style.clone());
        hover_paints_only(&tree, id, &style)
    }

    #[test]
    fn a_hover_whose_colours_are_vars_is_paint_when_they_resolve_to_a_pair_that_paints() {
        let theme = r##""--blue":"#3b82f6","--red":"#ef4444","--white":"#ffffff","--clear":"transparent""##;
        assert!(held_hover_paints(&format!(r##"{{{theme},"backgroundColor":"var(--blue)","hover":{{"backgroundColor":"var(--red)"}}}}"##)));
        assert!(held_hover_paints(&format!(r##"{{{theme},"color":"var(--white)","hover":{{"color":"var(--red)"}}}}"##)));
        assert!(held_hover_paints(&format!(r##"{{{theme},"backgroundColor":"#223344","hover":{{"backgroundColor":"var(--red)"}}}}"##)));
        assert!(held_hover_paints(&format!(r##"{{{theme},"borderBottom":"1px solid #112233","hover":{{"borderBottomColor":"var(--red)"}}}}"##)));
        // A background keeps its quad, so one that turns transparent is written over it, as a literal one is.
        assert!(held_hover_paints(&format!(r##"{{{theme},"backgroundColor":"var(--blue)","hover":{{"backgroundColor":"var(--clear)"}}}}"##)));
        assert!(hover_paints(r##"{"backgroundColor":"#3b82f6","hover":{"backgroundColor":"transparent"}}"##));
    }

    #[test]
    fn a_hover_whose_vars_change_what_is_painted_in_kind_is_not() {
        let theme = r##""--red":"#ef4444","--white":"#ffffff","--clear":"transparent","--w":"4px""##;
        // A text and a border that turn transparent paint nothing: an operation less.
        assert!(!held_hover_paints(&format!(r##"{{{theme},"color":"var(--white)","hover":{{"color":"var(--clear)"}}}}"##)));
        assert!(!held_hover_paints(&format!(r##"{{{theme},"borderBottom":"1px solid #112233","hover":{{"borderBottomColor":"var(--clear)"}}}}"##)));
        // A state that sets a custom property, whatever it feeds.
        assert!(!held_hover_paints(&format!(r##"{{{theme},"color":"var(--white)","hover":{{"--white":"#000000"}}}}"##)));
        assert!(!held_hover_paints(&format!(r##"{{{theme},"color":"var(--white)","hover":{{"color":"var(--red)","--red":"#000000"}}}}"##)));
        // A property that is not a colour, and a value that is not one.
        assert!(!held_hover_paints(&format!(r##"{{{theme},"width":10,"hover":{{"width":"var(--w)"}}}}"##)));
        assert!(!held_hover_paints(&format!(r##"{{{theme},"opacity":0.5,"hover":{{"opacity":"var(--w)"}}}}"##)));
        assert!(!held_hover_paints(&format!(r##"{{{theme},"color":"var(--white)","hover":{{"color":"var(--missing)"}}}}"##)));
        assert!(!held_hover_paints(&format!(r##"{{{theme},"color":"var(--white)","hover":{{"color":"var(--w)"}}}}"##)));
        assert!(!held_hover_paints(&format!(r##"{{{theme},"backgroundColor":"var(--red)","hover":{{"background":"linear-gradient(red, var(--red))"}}}}"##)));
    }

    #[test]
    fn the_custom_properties_come_from_the_elements_above() {
        let parent = crate::css::var_substitution::parse(br##"{"--blue":"#3b82f6","--clear":"transparent"}"##).unwrap();
        let child = crate::css::var_substitution::parse(br##"{"color":"var(--blue)","hover":{"color":"var(--clear)"}}"##).unwrap();
        let (mut tree, id) = with_child(parent, child.clone());
        assert!(!hover_paints_only(&tree, 2, &child), "the text turns transparent");
        let paler = crate::css::var_substitution::parse(br##"{"--blue":"#3b82f6","--clear":"#00000080"}"##).unwrap();
        tree.set_style_desc(id, paler);
        assert!(hover_paints_only(&tree, 2, &child));
        // An element above that declares one in a state may be in it: not known.
        let conditional = crate::css::var_substitution::parse(br##"{"--blue":"#3b82f6","focusWithin":{"--clear":"transparent"}}"##).unwrap();
        tree.set_style_desc(id, conditional);
        assert!(!hover_paints_only(&tree, 2, &child));
    }

    #[test]
    fn a_var_does_not_make_an_element_restyle_beyond_a_hover_unless_it_is_not_a_colour() {
        let lifts = |json: &str| {
            let style = crate::css::var_substitution::parse(json.as_bytes()).unwrap();
            let (tree, id) = tree_of(style);
            let element = &tree.elements[&id];
            let hover = element.style.as_deref().map(paint_hover_of);
            let (colors, lengths) = (ColorContext::root(Scheme::Light), LengthContext::initial(0.0, 0.0));
            may_lift_in_any_state(&tree, element, hover, &colors, &lengths, &Default::default())
        };
        assert!(!lifts(r##"{"backgroundColor":"var(--a)","color":"var(--b)","hover":{"backgroundColor":"var(--c)"}}"##));
        assert!(lifts(r##"{"opacity":"var(--a)","hover":{"backgroundColor":"var(--c)"}}"##));
        assert!(lifts(r##"{"backgroundColor":"red","hover":{"opacity":"var(--c)"}}"##));
        assert!(lifts(r##"{"width":"var(--a)"}"##));
    }

    #[test]
    fn a_custom_property_a_hover_sets_may_feed_anything() {
        assert!(!hover_paints(r##"{"backgroundColor":"#fff","hover":{"backgroundColor":"#eee","--x":"1px"}}"##));
    }

    fn with_child(style: StyleDesc, child: StyleDesc) -> (RetainedTree, u64) {
        let mut tree = RetainedTree::new();
        tree.create_element(1, "div".to_string());
        tree.create_element(2, "div".to_string());
        tree.set_root(1);
        tree.append_child(1, 2);
        tree.set_style_desc(1, style);
        tree.set_style_desc(2, child);
        (tree, 1)
    }

    #[test]
    fn a_colour_a_transition_below_inherits_is_paint_whatever_the_list_below_names() {
        let parent = style(r##"{"color":"blue","hover":{"color":"red"}}"##);
        for below in [
            r##"{"transition":"color 1s"}"##,
            r##"{"transition":"all 1s"}"##,
            r##"{"transition":"color 1s, transform 1s"}"##,
            r##"{"hover":{"transition":"width 1s"}}"##,
            r##"{"color":"blue"}"##,
        ] {
            let (tree, id) = with_child(parent.clone(), style(below));
            assert!(hover_paints_only(&tree, id, &parent), "{below}");
        }
    }

    #[test]
    fn a_transition_list_does_not_make_an_element_restyle_beyond_a_hover() {
        let lifts = |json: &str| {
            let (tree, id) = tree_of(style(json));
            let element = &tree.elements[&id];
            let hover = element.style.as_deref().map(paint_hover_of);
            let (colors, lengths) = (ColorContext::root(Scheme::Light), LengthContext::initial(0.0, 0.0));
            (may_lift_in_any_state(&tree, element, hover, &colors, &lengths, &Default::default()), can_run_a_lift(element.style.as_deref().expect("a style")))
        };
        assert_eq!(lifts(r##"{"backgroundColor":"#fff","transition":"background-color 1s","hover":{"backgroundColor":"#eee"}}"##), (false, false));
        // A list that names more than colours lifts nothing until a run of an opacity or a transform is current, which
        // `Retain::can_be_patch_root` asks of what runs; the scan only says the list could.
        assert_eq!(lifts(r##"{"backgroundColor":"#fff","transition":"all 1s","hover":{"backgroundColor":"#eee"}}"##), (false, true));
        assert_eq!(lifts(r##"{"backgroundColor":"#fff","transition":"opacity 1s","hover":{"backgroundColor":"#eee"}}"##), (false, true));
        assert_eq!(lifts(r##"{"backgroundColor":"#fff","transition":"background-color 1s, transform 1s","hover":{"backgroundColor":"#eee"}}"##), (false, true));
        // A `var()` in how a transition runs (Tailwind's duration and timing function) lifts nothing; one in what it runs on is a list not known.
        let held = |json: &str| {
            let (tree, id) = tree_of(crate::css::var_substitution::parse(json.as_bytes()).expect("a style"));
            let element = &tree.elements[&id];
            let hover = element.style.as_deref().map(paint_hover_of);
            let (colors, lengths) = (ColorContext::root(Scheme::Light), LengthContext::initial(0.0, 0.0));
            may_lift_in_any_state(&tree, element, hover, &colors, &lengths, &Default::default())
        };
        assert!(!held(r##"{"transitionProperty":"opacity","transitionDuration":"var(--tw-duration, 150ms)","transitionTimingFunction":"var(--ease)"}"##));
        assert!(held(r##"{"transitionProperty":"var(--p)","transitionDuration":"150ms"}"##));
        assert!(held(r##"{"width":"var(--w)","transitionDuration":"var(--d)"}"##));
        // The lists of a state count, as they do for what a hover starts.
        assert_eq!(lifts(r##"{"backgroundColor":"#fff","transition":"background-color 1s","hover":{"backgroundColor":"#eee","transition":"all 1s"}}"##).1, true);
    }

    #[test]
    fn what_the_memo_keeps_of_styles_is_what_they_say_without_it() {
        use crate::style_memo::StyleMemo;
        use std::sync::Arc;
        let styles: Vec<Arc<StyleDesc>> = [
            r##"{"backgroundColor":"#fff","hover":{"backgroundColor":"#eee"}}"##,
            r##"{"backgroundColor":"#fff","hover":{"backgroundColor":"#ddd"}}"##,
            r##"{"color":"blue","hover":{"color":"red"}}"##,
            r##"{"color":"blue","hasHover":{"color":"red"},"hover":{"opacity":0.5}}"##,
            r##"{"borderBottom":"1px solid #f4f4f5","hover":{"borderBottomColor":"red"}}"##,
            r##"{"borderBottom":"1px solid #f4f4f5","hover":{"borderBottom":"2px solid red"}}"##,
            r##"{"backgroundColor":"#fff","transition":"background-color 150ms","hover":{"backgroundColor":"#eee"}}"##,
            r##"{"hover":{"width":4}}"##,
            r##"{"backgroundColor":"#eee"}"##,
            r##"{"groupHover":{"color":"red"},"hover":{"color":"red"}}"##,
            r##"{"color":"blue","active":{"color":"red"},"disabled":{"opacity":0.5}}"##,
            r##"{"color":"blue","active":{"color":"green"},"disabled":{"opacity":0.4}}"##,
        ]
        .iter()
        .map(|json| Arc::new(style(json)))
        .collect();
        let (mut one, mut two) = (StyleMemo::default(), StyleMemo::default());
        let (mut said, mut said_no) = (0, 0);
        for left in &styles {
            // Twice: the second answer is the one kept.
            for _ in 0..2 {
                let kept = one.of_one(left, paint_hover_of);
                assert_eq!(kept, paint_hover_of(left));
                said += usize::from(kept);
                said_no += usize::from(!kept);
            }
            for right in &styles {
                for _ in 0..2 {
                    let kept = two.of_two(left, right, restyle_paints_of);
                    assert_eq!(kept, restyle_paints_of(left, right));
                    said += usize::from(kept);
                    said_no += usize::from(!kept);
                }
            }
        }
        assert!(said > 20 && said_no > 20, "the styles are told apart: {said} yes, {said_no} no");
        assert_eq!(one.counts().1, styles.len() as u64, "a style is judged once, whatever is below it");
        assert_eq!(two.counts().1, (styles.len() * styles.len()) as u64);
    }

    #[test]
    fn a_style_is_flagged_for_a_patchable_root_when_all_it_declares_is_paint() {
        assert!(paint_hover_of(&style(r##"{"backgroundColor":"#fff","hover":{"backgroundColor":"#eee"}}"##)));
        assert!(!paint_hover_of(&style(r##"{"hover":{"width":4}}"##)));
        assert!(!paint_hover_of(&style(r##"{"backgroundColor":"#eee"}"##)));
    }

    #[test]
    fn a_colour_that_appears_or_goes_is_an_operation_more_or_less() {
        // gpui paints no glyph or shadow of a colour with no alpha, nor a quad for a border.
        assert!(!hover_paints(r##"{"color":"red","hover":{"color":"transparent"}}"##), "a text that goes");
        assert!(!hover_paints(r##"{"borderBottom":"1px solid transparent","hover":{"borderBottomColor":"red"}}"##));
        assert!(!hover_paints(r##"{"boxShadow":"0 1px 2px transparent","hover":{"boxShadow":"0 1px 2px #f00"}}"##));
        assert!(!hover_paints(r##"{"outlineColor":"transparent","hover":{"outlineColor":"red"}}"##));
        assert!(hover_paints(r##"{"backgroundColor":"#fff","hover":{"backgroundColor":"rgba(0, 0, 0, 0.1)"}}"##), "alpha is some");
        assert!(hover_paints(r##"{"backgroundColor":"transparent","hover":{"backgroundColor":"rgba(0, 0, 0, 0)"}}"##));
    }

    #[test]
    fn a_background_that_appears_or_goes_is_paint_because_the_quad_is_kept() {
        assert!(hover_paints(r##"{"hover":{"backgroundColor":"#eee"}}"##), "a background that appears");
        assert!(hover_paints(r##"{"hover":{"background":"#eee"}}"##));
        assert!(hover_paints(r##"{"backgroundColor":"#eee","hover":{"backgroundColor":"transparent"}}"##));
        assert!(hover_paints(r##"{"backgroundColor":"transparent","hover":{"backgroundColor":"#eee"}}"##));
        assert!(hover_paints(r##"{"hasHover":{"backgroundColor":"#eee"}}"##));
        // The row of the Mailbox bench: a border and no background, which the hover gives.
        assert!(hover_paints(
            r##"{"position":"relative","height":72,"borderBottom":"1px solid #F4F4F5","userSelect":"none","hover":{"backgroundColor":"#F4F4F5"}}"##
        ));
    }

    #[test]
    fn a_background_that_is_more_than_a_colour_is_still_an_operation_more_or_less() {
        // The colour of `background-clip: text` is a layer of its own, and a value that is not a colour a layer.
        assert!(!hover_paints(r##"{"backgroundClip":"text","hover":{"backgroundColor":"#eee"}}"##));
        assert!(!hover_paints(r##"{"hover":{"background":"url(a.png) #eee"}}"##));
        assert!(!hover_paints(r##"{"hover":{"backgroundImage":"linear-gradient(red, blue)"}}"##));
    }

    #[test]
    fn only_an_element_whose_hover_sets_a_background_keeps_the_quad() {
        assert!(style(r##"{"hover":{"backgroundColor":"#eee"}}"##).keeps_background_quad());
        assert!(style(r##"{"hasHover":{"background":"#eee"}}"##).keeps_background_quad());
        assert!(!style(r##"{"backgroundColor":"#eee"}"##).keeps_background_quad());
        assert!(!style(r##"{"hover":{"color":"red"}}"##).keeps_background_quad());
        assert!(!style(r##"{"active":{"backgroundColor":"#eee"},"groupHover":{"backgroundColor":"#eee"}}"##).keeps_background_quad());
        // The style folded from it remembers, with the hover folded in or away.
        let declared = style(r##"{"hover":{"backgroundColor":"#eee"}}"##);
        assert!(resolve_pointer_states(&declared, PointerStates::default()).keeps_background_quad());
        assert!(resolve_pointer_states(&declared, PointerStates { hovered: true, ..Default::default() }).keeps_background_quad());
    }

    #[test]
    fn what_lifts_or_forms_a_layer_might_lift() {
        for lifting in [
            r##"{"position":"relative"}"##,
            r##"{"position":"absolute"}"##,
            r##"{"zIndex":1}"##,
            r##"{"opacity":0.5}"##,
            r##"{"transform":"scale(2)"}"##,
            r##"{"filter":"blur(2px)"}"##,
            r##"{"clipPath":"circle(50%)"}"##,
        ] {
            assert!(may_lift(&style(lifting)), "{lifting}");
        }
        for plain in [r##"{"position":"static"}"##, r##"{"opacity":1}"##, r##"{"transform":"none"}"##, r##"{"backgroundColor":"red"}"##] {
            assert!(!may_lift(&style(plain)), "{plain}");
        }
    }

    /// Whether the element 1 of a tree whose style is `json` (a form control, as `control` says) may lift in some state.
    fn lifts_in_any_state(json: &str, control: Option<&str>) -> bool {
        let style = crate::css::var_substitution::parse(json.as_bytes()).unwrap();
        let (mut tree, id) = tree_of(style);
        if let Some(control) = control {
            tree.set_custom_prop(id, "formControl".to_string(), serde_json::json!(control));
        }
        let element = &tree.elements[&id];
        let hover = element.style.as_deref().map(paint_hover_of);
        let (colors, lengths) = (ColorContext::root(Scheme::Light), LengthContext::initial(0.0, 0.0));
        let lifts = may_lift_in_any_state(&tree, element, hover, &colors, &lengths, &Default::default());
        assert_eq!(lifts, !forms_context_in_every_state(&tree, element, hover, &colors, &lengths, &Default::default()) && lifts);
        lifts
    }

    #[test]
    fn a_state_block_that_declares_only_what_cannot_lift_restacks_nothing() {
        // shadcn's button: a focus ring that Tailwind v4 builds from custom properties, a pressed background, a border colour.
        let button = r##"{
            "--tw-ring-shadow":"0 0 0 3px var(--tw-ring-color)","--tw-ring-color":"#3b82f680",
            "backgroundColor":"#111","color":"#fff","transitionProperty":"color, background-color, box-shadow",
            "transitionDuration":"var(--tw-duration, 150ms)",
            "focusVisible":{"outlineStyle":"solid","outlineWidth":2,"outlineOffset":2,"outlineColor":"#3b82f6",
                "boxShadow":"var(--tw-ring-shadow)","borderColor":"var(--ring)"},
            "focus":{"outline":"2px solid #3b82f6"},
            "active":{"backgroundColor":"var(--primary-active)","color":"white"},
            "hasFocus":{"borderColor":"red"},
            "disabled":{"pointerEvents":"none","cursor":"default","opacity":0.5},
            "hover":{"backgroundColor":"#222"}
        }"##;
        assert!(!lifts_in_any_state(button, Some("enabled")));
        assert!(!lifts_in_any_state(button, None), "not a control: neither disabled nor enabled applies");
    }

    #[test]
    fn a_state_block_that_declares_anything_that_can_lift_restacks() {
        for block in [
            r##""active":{"transform":"scale(.95)"}"##,
            r##""active":{"scale":"0.95"}"##,
            r##""focus":{"opacity":0.6}"##,
            r##""focusVisible":{"position":"relative","zIndex":2}"##,
            r##""focusWithin":{"filter":"blur(1px)"}"##,
            r##""groupHover":{"opacity":0.5}"##,
            r##""hasActive":{"clipPath":"inset(0)","backgroundColor":"red"}"##,
            r##""focus":{"backgroundColor":"red","opacity":"var(--o)"}"##,
            r##""focus":{"hover":{"transform":"scale(2)"}}"##,
            r##""focus":{"backgroundColor":"red","width":4}"##,
        ] {
            assert!(lifts_in_any_state(&format!("{{{block}}}"), Some("enabled")), "{block}");
        }
    }

    #[test]
    fn a_disabled_or_enabled_block_is_read_in_the_state_the_element_is_in() {
        let faded = r##"{"disabled":{"opacity":0.5},"backgroundColor":"#111"}"##;
        assert!(!lifts_in_any_state(faded, Some("enabled")), "an enabled button is not faded");
        assert!(lifts_in_any_state(faded, Some("disabled")), "a disabled one is, as a declared opacity is");
        assert!(!lifts_in_any_state(faded, None), "a div that is no control is neither");
        let dimmed = r##"{"enabled":{"transform":"scale(1.02)"}}"##;
        assert!(lifts_in_any_state(dimmed, Some("enabled")));
        assert!(!lifts_in_any_state(dimmed, Some("disabled")));
        // A var() in a state block is held as any state, whatever the control is.
        assert!(lifts_in_any_state(r##"{"disabled":{"opacity":"var(--o)"}}"##, Some("enabled")));
    }

    #[test]
    fn a_has_disabled_block_follows_the_controls_below() {
        let wrapper = style(r##"{"hasDisabled":{"opacity":0.6},"hasEnabled":{"transform":"scale(1.01)"}}"##);
        let mut tree = RetainedTree::new();
        for id in 1..=3 {
            tree.create_element(id, "div".to_string());
        }
        tree.set_root(1);
        tree.append_child(1, 2);
        tree.append_child(2, 3);
        tree.set_style_desc(1, wrapper);
        let (colors, lengths) = (ColorContext::root(Scheme::Light), LengthContext::initial(0.0, 0.0));
        let lifts = |tree: &RetainedTree| may_lift_in_any_state(tree, &tree.elements[&1], Some(false), &colors, &lengths, &Default::default());
        assert!(!lifts(&tree), "no control below");
        tree.set_custom_prop(3, "formControl".to_string(), serde_json::json!("enabled"));
        assert!(lifts(&tree), "an enabled control below: the `hasEnabled` block applies");
        tree.set_custom_prop(3, "formControl".to_string(), serde_json::Value::Null);
        assert!(!lifts(&tree));
        tree.set_custom_prop(3, "formControl".to_string(), serde_json::json!("disabled"));
        assert!(lifts(&tree), "a disabled control below: the `hasDisabled` block applies");
    }

    #[test]
    fn a_write_of_disabled_moves_the_revision_of_every_element_above() {
        let mut tree = RetainedTree::new();
        for id in 1..=3 {
            tree.create_element(id, "div".to_string());
        }
        tree.set_root(1);
        tree.append_child(1, 2);
        tree.append_child(2, 3);
        tree.set_custom_prop(3, "formControl".to_string(), serde_json::json!("enabled"));
        let revisions = |tree: &RetainedTree| [1, 2, 3].map(|id| tree.elements[&id].subtree_revision);
        for (key, value) in [("formControl", serde_json::json!("disabled")), ("formControl", serde_json::json!("enabled"))] {
            let before = revisions(&tree);
            tree.set_custom_prop(3, key.to_string(), value);
            let after = revisions(&tree);
            assert!(before.iter().zip(&after).all(|(before, after)| after > before), "{before:?} {after:?}");
        }
    }
}
