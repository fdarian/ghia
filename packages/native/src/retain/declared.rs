//! The exclusions the build makes (`Retain::exclude`), as far as the tree says them before any build.
//!
//! A scan of a patch root (`Retain::can_be_patch_root`) asks this of every element in it: a root that holds an excluded
//! element is left unrecorded, and so is every root inside it, which a patch then finds none of. The build decides each
//! exclusion at a site of its own (`renderer.rs`, `build_element_in` and the builders it calls); a change to one of those
//! sites is a change here, and the test renderer checks that they agree ([`Retain::check_declared`]).
//!
//! The scan is an optimisation, and the build is the backstop: an exclusion this misses leaves the root to be refused when
//! it is left (today's behaviour), one it invents refuses a root the build would have recorded, and loses its patches without
//! a sign.

use super::Exclusion;
use crate::retained_tree::{RetainedElement, RetainedTree};
use crate::style::StyleDesc;

/// A set of [`Exclusion`]s.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Reasons(u16);

const _: () = assert!(Exclusion::ALL.len() <= u16::BITS as usize, "`Reasons` holds one bit for each `Exclusion`");

impl Reasons {
    pub(crate) fn insert(&mut self, reason: Exclusion) {
        self.0 |= 1 << reason as u8;
    }

    /// The first of them in the order of the report.
    pub(crate) fn first(self) -> Option<Exclusion> {
        Exclusion::ALL.into_iter().find(|reason| self.0 & (1 << *reason as u8) != 0)
    }

    /// What of them is a reason `declared` covers (all but those that need what a build makes: [`Exclusion::declared`]).
    #[cfg(feature = "test-support")]
    pub(crate) fn covered(self) -> Self {
        let mut uncovered = Self::default();
        for reason in [Exclusion::CustomElement, Exclusion::Svg, Exclusion::CollapsedTable] {
            uncovered.insert(reason);
        }
        Self(self.0 & !uncovered.0)
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn remove(&mut self, reason: Exclusion) {
        self.0 &= !(1 << reason as u8);
    }
}

impl std::fmt::Debug for Reasons {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(Exclusion::ALL.into_iter().filter(|reason| self.0 & (1 << *reason as u8) != 0).map(Exclusion::name)).finish()
    }
}

impl Exclusion {
    /// The exclusion a `position` gives: the build reads it from the style it builds, which is what the element declares
    /// but for motion and focus variants (`position` is neither animated nor transitioned, so only a focus variant that
    /// sets it differs).
    pub(crate) fn of_position(position: Option<&str>) -> Option<Self> {
        match position {
            Some("sticky") => Some(Self::Sticky),
            Some("fixed") => Some(Self::Fixed),
            _ => None,
        }
    }

    /// The reason the build will exclude `element` from every retained record, as far as its declared style, props,
    /// listeners and kind say it: what a scan of a patch root asks of each element in it.
    ///
    /// Not here, because no declared fact gives it: an `<svg>` or a custom element (whether either is excluded is what its
    /// instance says after it is rendered, `CustomElement::retain_state`, an `<svg>` not yet rasterised), the part of a
    /// virtual list that reports `onVisibleRange` (a queued scroll), and what is inside an `anchored` element, a
    /// `highlight` or a collapsed table (the build excludes those on entry, from what the element inherits). The parts of a
    /// collapsed table are excluded from a root that holds the table but not the table itself, so it is the element that
    /// declares `border-collapse: collapse` and has a child; a table inside one that does is excluded as a part, and the
    /// root it is in is refused for that, as it was.
    ///
    /// Where the build decides from a style that motion or a focus variant folded (`position`, `lays_out_unstably`: a
    /// natural width a motion asks for), this reads the style the element declares. A scroller is only excluded where the
    /// build has a scroll handle for it, which is a host element that is not `display: contents`.
    pub(crate) fn declared(tree: &RetainedTree, element: &RetainedElement) -> Option<Self> {
        Self::declared_in(tree, element, element.style.as_deref()).first()
    }

    /// [`Exclusion::declared`] for all of them, and for the style the element is built in.
    pub(crate) fn declared_in(tree: &RetainedTree, element: &RetainedElement, style: Option<&StyleDesc>) -> Reasons {
        let mut reasons = Reasons::default();
        let props = element.custom_props();
        if props.contains_key("highlight") {
            reasons.insert(Self::Highlight);
        }
        if props.contains_key("layout") {
            reasons.insert(Self::LayoutAnimation);
        }
        let kind = element.element_type.as_str();
        let host = crate::text::inline::is_host_type(kind);
        let contents = host && crate::layout::contents::is_display_contents(element);
        if contents {
            reasons.insert(Self::DisplayContents);
        } else if kind == "virtual-list" && !host {
            reasons.insert(Self::VirtualList);
        } else if kind == "anchored" && !host {
            reasons.insert(Self::Anchored);
        }
        let Some(style) = style else {
            return reasons;
        };
        if let Some(reason) = Self::of_position(style.position.as_deref()) {
            reasons.insert(reason);
        }
        if style.lays_out_unstably() {
            reasons.insert(Self::UnstableLayout);
        }
        if host && !contents {
            // The root and the body are built with the overflow that the document scrolls by (`viewport`), not their own: a
            // style the build rewrote for that already says it, and one that is the declared style is rewritten here.
            let own = crate::scroll::Axes::of(style);
            let axes = if element.style.as_deref().is_some_and(|declared| std::ptr::eq(declared, style)) {
                crate::viewport::declared_axes(tree, element, own)
            } else {
                own
            };
            if axes.scrolls_for_user() {
                reasons.insert(Self::Scroller);
            }
            if axes.scrolls() && tree.scroll_reporting().wants(tree, element) {
                reasons.insert(Self::PaintReporter);
            }
        }
        let collapses = style.border_collapse == Some(crate::css::table::BorderCollapse::Collapse);
        if collapses && !crate::layout::generated::layout_children(tree, element).is_empty() {
            reasons.insert(Self::CollapsedTable);
        }
        reasons
    }
}

#[cfg(feature = "test-support")]
impl super::Retain {
    /// Whether the exclusions the build made of the element it has just built (`Retain::exclude`, which a build site calls)
    /// are those [`Exclusion::declared_in`] says of it, for `style`, the style it was built in; a difference is counted
    /// (`perf_counters::declared_mismatch`) and written to stderr. Off but for the test renderer, as the work is a pass over
    /// the declared facts of every element built.
    ///
    /// Compared on the style the element was built in, so a motion or a focus variant that folds a style does not count. The
    /// reasons that need what a build makes (a custom element, an `<svg>`, a collapsed table's parts) are not compared, and a
    /// virtual list's `onVisibleRange` reporter is not declared.
    pub(crate) fn check_declared(&mut self, tree: &RetainedTree, element: &RetainedElement, style: Option<&StyleDesc>) {
        if !self.declared_guard {
            return;
        }
        let Some(node) = self.top() else {
            return;
        };
        let mut built = node.own_exclusions.covered();
        if element.element_type == "virtual-list" {
            built.remove(Exclusion::PaintReporter);
        }
        let declared = Exclusion::declared_in(tree, element, style).covered();
        if built != declared {
            crate::perf_counters::declared_mismatch();
            eprintln!("[retain] element {} was excluded for {built:?} and is declared to be for {declared:?}", element.id);
        }
    }

    /// Turns the check of [`Retain::check_declared`] on.
    pub(crate) fn guard_declared(&mut self) {
        self.declared_guard = true;
    }
}
