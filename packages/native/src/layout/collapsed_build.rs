//! What the build of a table with `border-collapse: collapse` does around its parts: resolves the edges the table paints
//! before the parts are built, settles them after (`settle`), keeps the borders each part was painted with, and says which
//! of them follow the text colour. `renderer.rs` only calls these. The rules are in docs/fork/retention.md
//! (Tables with collapsed borders) and docs/fork/layout.md (Tables).

use std::collections::HashMap;

use crate::css::border::{LineStyle, SideBorder};
use crate::layout::table::Part;
use crate::layout::table_grid::{BoxKey, Grid};
use crate::renderer::{BuildCtx, Inherited, EMPTY_STYLE};
use crate::resolved_style::ResolvedStyles;
use crate::retained_tree::{RetainedElement, RetainedTree};
use crate::style::StyleDesc;

/// The table a collapsed border is resolved for.
#[derive(Clone, Copy)]
pub(crate) enum CollapsedTable<'a> {
    Element(&'a RetainedElement, Option<&'a StyleDesc>),
    /// The anonymous table around these table parts, which has no style of its own.
    Anonymous(BoxKey, &'a [u64]),
}

impl CollapsedTable<'_> {
    fn key(&self) -> BoxKey {
        match self {
            CollapsedTable::Element(element, _) => BoxKey::Element(element.id),
            CollapsedTable::Anonymous(key, _) => *key,
        }
    }
}

/// Resolves the collapsed borders of `table` for its cells and itself, keeps them in the tree for its parts to read, and
/// notes the borders its parts are resolved with in `ctx.collapsed`.
pub(crate) fn resolve(ctx: &mut BuildCtx, table: CollapsedTable, scale: f32) {
    let (key, resolved, used) = resolve_borders(ctx, table, scale);
    if let Some(resolved) = resolved {
        let moved = ctx.tree.resolved.borrow_mut().collapsed.insert(key, resolved);
        // A part the frame replays keeps the widths of the build that made it: one that has others now is built.
        ctx.retain.borders_moved(ctx.tree, &moved);
    }
    ctx.collapsed.note(used);
}

/// The collapsed borders of `table` as its parts' records say they are painted now, the key the table is kept under, and
/// the borders each part was read with.
fn resolve_borders(
    ctx: &BuildCtx,
    table: CollapsedTable,
    scale: f32,
) -> (BoxKey, Option<crate::layout::collapse::Resolved>, Vec<(u64, [SideBorder; 4])>) {
    /// The borders of `element` and, below a table, row group, row or column group, of its children, each read
    /// with the colours and lengths it inherits. A child is built after the table, so its borders are the ones
    /// its last build painted, transitions, animations and `motion` included, else the ones it declares with the
    /// pointer's states folded in. The table builds again when a child is painted with other widths or styles, and
    /// paints the colours its children were painted with (`settle`).
    fn walk(ctx: &BuildCtx, element: &RetainedElement, style: Option<&StyleDesc>, inherited: &Inherited, is_table: bool, sides: &mut HashMap<u64, [SideBorder; 4]>) {
        sides.insert(
            element.id,
            crate::css::border::sides(style.unwrap_or(&EMPTY_STYLE), &inherited.colors, &inherited.lengths),
        );
        if !is_table && !matches!(crate::layout::table::part(element), Some(Part::RowGroup(_) | Part::Row | Part::ColumnGroup)) {
            return;
        }
        let children = crate::layout::order::children_in_order(ctx.tree, element);
        for child in children.iter().filter_map(|id| ctx.tree.elements.get(id)) {
            walk_child(ctx, child, inherited, sides);
        }
    }

    fn walk_child(ctx: &BuildCtx, child: &RetainedElement, inherited: &Inherited, sides: &mut HashMap<u64, [SideBorder; 4]>) {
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
            (BoxKey::Element(element.id), Grid::build(ctx.tree, element, !fixed), sides[&element.id])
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
    (key, resolved, sides.into_iter().filter(|(id, _)| Some(*id) != table_id).collect())
}

/// Settles the collapsed borders of `table` once its parts are built, which came after the table resolved them with the
/// borders their last build painted. The colours are the ones they are painted with now: the table paints the edges with
/// them. A part painted with other widths or styles has moved the lines the table laid out by, so the table builds again
/// before it is presented. `used_from` is [`UsedBorders::len`](crate::layout::table::UsedBorders) before the table
/// resolved them.
pub(crate) fn settle(ctx: &mut BuildCtx, table: CollapsedTable, used_from: usize, window: &mut gpui::Window) {
    let key = table.key();
    let used = ctx.collapsed.since(used_from);
    let moved = {
        let resolved = ctx.tree.resolved.borrow();
        used.iter().any(|(id, used)| resolved.borders_of(*id).is_some_and(|painted| !crate::layout::collapse::same_geometry(&painted, used)))
    };
    if moved {
        window.request_redraw_before_present();
        // The pass that follows resolves the table again, so it has to be built, and the cells whose widths changed with it.
        ctx.retain.borders_unsettled(match key {
            BoxKey::Element(id) => id,
            BoxKey::Anonymous { container, .. } => container,
        });
    }
    ctx.tree.resolved.borrow_mut().repaint_collapsed(key);
}

/// Keeps the borders `element` is painted with when it is a part of a collapsed table, which the table reads to share its
/// edges, and whether they follow the text colour. An element built outside one drops them: a table that stopped
/// collapsing would otherwise leave its former parts looking like parts, and a hover over one a frame built whole.
pub(crate) fn record_part(ctx: &mut BuildCtx, element: &RetainedElement, folded: Option<&StyleDesc>) {
    if !(ctx.inherited.table.collapse && crate::layout::table::part(element).is_some()) {
        ctx.tree.resolved.borrow_mut().forget_borders(element.id);
        return;
    }
    let (sides, reads) = ctx
        .inherited
        .colors
        .watch_reads(|| crate::css::border::sides(folded.unwrap_or(&EMPTY_STYLE), &ctx.inherited.colors, &ctx.inherited.lengths));
    let follows = reads != crate::color::ColorReads::None;
    let was = ctx.tree.resolved.borrow().follows_color(element.id);
    ctx.tree.resolved.borrow_mut().record_borders(element.id, sides, follows);
    // The part above asked its parts by their records, which were built before this commit: a run of its colour that it took for
    // a patch of its own paints the border of this part, which only the table does.
    if follows && was == Some(false) {
        ctx.retain.borders_follow_colour_run();
    }
}

/// Whether the borders of the part `id`, or of a part below it, are the text colour (`currentColor` or a colour made of it)
/// as of their last build: a change of `color` on `id` is a change of the borders the table paints. A part that was never
/// built may.
pub(crate) fn borders_follow_color(tree: &RetainedTree, id: u64) -> bool {
    follows(tree, &tree.resolved.borrow(), id)
}

fn follows(tree: &RetainedTree, resolved: &ResolvedStyles, id: u64) -> bool {
    resolved.follows_color(id).is_none_or(|own| own) || below_follow(tree, resolved, id)
}

/// Whether a part below `id` follows the text colour, as of its last build.
fn below_follow(tree: &RetainedTree, resolved: &ResolvedStyles, id: u64) -> bool {
    let Some(element) = tree.elements.get(&id) else { return false };
    matches!(crate::layout::table::part(element), Some(Part::RowGroup(_) | Part::Row | Part::ColumnGroup))
        && crate::layout::order::children_in_order(tree, element).iter().any(|child| {
            tree.elements
                .get(child)
                .is_some_and(|child| crate::layout::table::part(child).is_some() && !crate::layout::box_generation::is_display_none(child))
                && follows(tree, resolved, *child)
        })
}

/// Whether the borders of the part `id` follow the text colour, with `style` the style it is built with now: whether its own
/// borders do is asked of that (its record is the last build's, and a commit may have changed it), and the parts below it are
/// asked by their records, which this build has not reached.
fn borders_follow_color_now(
    tree: &RetainedTree,
    id: u64,
    style: Option<&StyleDesc>,
    colors: &crate::color::ColorContext,
    lengths: &crate::css::length::LengthContext,
) -> bool {
    colors.would_read(|| {
        crate::css::border::sides(style.unwrap_or(&EMPTY_STYLE), colors, lengths);
    }) || below_follow(tree, &tree.resolved.borrow(), id)
}

/// Whether what runs on the part `element` changes the borders the table paints: a border colour, or the text colour that
/// the borders of the part follow. Such a run only paints, but not in the part: the table is the unit of it. `style` is the
/// style being built now.
pub(crate) fn borders_are_the_tables(ctx: &BuildCtx, element: &RetainedElement, state_id: u64, style: Option<&StyleDesc>) -> bool {
    is_part(ctx, element)
        && crate::motion::animates_border_colour(ctx.css_transitions, ctx.css_animations, ctx.motion_states, element.id, || {
            // The borders are resolved from the style with the focus variants laid over it, as `record_part` does.
            let folded = style.map(|style| ctx.focus_styles.folded(state_id, style, ctx.focus_handles.contains_key(&state_id)));
            borders_follow_color_now(ctx.tree, element.id, folded.as_deref(), &ctx.inherited.colors, &ctx.inherited.lengths)
        })
}

/// Whether the text colour of the part `element` runs and no border follows it as of the records of the parts below it. A part
/// below that is built after this one, and has borders that follow the colour now, makes the table the unit of the run
/// (`record_part`).
pub(crate) fn text_colour_runs_on_part(ctx: &BuildCtx, element: &RetainedElement) -> bool {
    is_part(ctx, element) && crate::motion::animates_text_colour(ctx.css_transitions, ctx.css_animations, ctx.motion_states, element.id)
}

fn is_part(ctx: &BuildCtx, element: &RetainedElement) -> bool {
    ctx.inherited.table.collapse && crate::layout::table::part(element).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{ColorContext, Scheme};

    fn style(json: &str) -> StyleDesc {
        serde_json::from_str(json).unwrap()
    }

    /// A row (1) with a cell (2) in it, with the borders each was last painted with: whether they followed the text colour.
    fn row_and_cell(row_followed: bool, cell_followed: bool) -> RetainedTree {
        let mut tree = RetainedTree::new();
        tree.create_element(1, "div".to_string());
        tree.create_element(2, "div".to_string());
        tree.append_child(1, 2);
        tree.set_root(1);
        tree.set_style_desc(1, style(r#"{"display":"table-row"}"#));
        tree.set_style_desc(2, style(r#"{"display":"table-cell"}"#));
        let colors = ColorContext::root(Scheme::Light);
        let lengths = crate::css::length::LengthContext::initial(0.0, 0.0);
        let sides = crate::css::border::sides(&EMPTY_STYLE, &colors, &lengths);
        tree.resolved.borrow_mut().record_borders(1, sides, row_followed);
        tree.resolved.borrow_mut().record_borders(2, sides, cell_followed);
        tree
    }

    fn follows_now(tree: &RetainedTree, row_style: &str) -> bool {
        let colors = ColorContext::root(Scheme::Light);
        let lengths = crate::css::length::LengthContext::initial(0.0, 0.0);
        borders_follow_color_now(tree, 1, Some(&style(row_style)), &colors, &lengths)
    }

    #[test]
    fn the_borders_a_part_has_now_decide_whether_they_follow_not_the_ones_of_its_last_build() {
        let followed = row_and_cell(true, false);
        assert!(!follows_now(&followed, r##"{"borderBottom":"1px solid #ccc"}"##), "a commit gave the borders a colour of their own");
        let literal = row_and_cell(false, false);
        assert!(follows_now(&literal, r##"{"borderBottom":"1px solid"}"##), "a commit made the borders the text colour");
        assert!(!follows_now(&literal, r##"{"borderBottom":"1px solid #ccc"}"##));
        assert!(!follows_now(&literal, "{}"), "no border is no border colour");
    }

    #[test]
    fn the_parts_below_are_asked_by_their_records() {
        let cell_follows = row_and_cell(false, true);
        assert!(follows_now(&cell_follows, r##"{"borderBottom":"1px solid #ccc"}"##));
        assert!(borders_follow_color(&cell_follows, 1), "as of the last build");
    }
}
