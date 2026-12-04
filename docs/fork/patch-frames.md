# Patch frames and dormant animations

A running animation should cost what it paints, not what the page holds. A *tick* is a frame whose only cause is the clock. When
everything that changed in a tick is how some elements paint, gpuix builds only those elements and gpui paints them again in the
frame already shown (a *patch*). When the animation is on content nobody sees, nothing is built or drawn (*dormant*). This file covers
both, the cases that used to defeat them, and what a patched tick still walks. How the next tick is asked for, and the display-link
pump behind it, is in [frames-and-wakes.md](frames-and-wakes.md#how-js-is-woken-patch-2). The retention layers a patch builds on are in
[retention.md](retention.md).

## A tick that costs the page (#62)

One colour loop on one text, with nothing else changing, cost a tick 0.94 ms on 500 nodes, 5.84 ms on 3000, 30.5 ms on 12000 and
85.8 ms on 30000, though the tick built 2 elements and painted 8 primitives. The same page drawn once with nothing changed (a forced
draw) took 49.2 ms at 30000.

A draw builds a new `Frame`, and everything a frame holds is copied into it once for each retained root it replays: scene
operations, hitboxes, dispatch nodes, element states, line layouts, accessibility nodes, and in gpuix what the tape republishes. The
profile at 30000 nodes was the bookkeeping of replaying 6000 roots: the element-state map and the id compares about 45%, moving
`RetainedState` 17%, the dispatch tree 7%, gpuix's `retained_root` closure and the bounds and text registries 9%. Layout was constant
and scene and paint were under 1%. A cheaper replay is still a step per root, so the page would still pay for what did not change.

So a tick whose only change is how some animations paint is drawn as Chrome repaints the display items that were damaged: the frame
that is shown is kept, the units that moved are built alone and painted again in it.

| nodes | tick drawn whole | tick patched | patching off |
|---|---|---|---|
| 500 | 0.94 ms | 0.22 ms | - |
| 3000 | 5.84 ms | 0.23 ms | 2.51 ms |
| 12000 | 30.5 ms | 0.22 ms | - |
| 30000 | 85.8 ms | 0.24 ms | 36.0 ms |

Test renderer, release addon built without LTO, 60 ticks 16 ms apart, `clockAdvance` between ticks. "Patching off" is the same page
with the cheaper replay of [retention.md](retention.md) and every tick drawn whole. A patched tick builds 1 element, prepaints and
paints 7, paints 8 primitives and replays no root, at every size; drawn whole it built 2, prepainted and painted 15, replayed 100
to 6000 roots and 800 primitives. The forced draw of the 30000 node page that changed nothing went from 49.2 ms to 3.75 ms with the
cheaper replay. An svg stroke dash loop like a button spinner costs 0.079 and 0.099 ms a tick at 500 and 5000 nodes (0.98 and 13.2
with patching off). In a live window with the display link (75 Hz, 8 s at 3000, 12000 and 30000 nodes) every tick after the first
full frame was patched and cost 0.6 to 1.0 ms at every size.

## Units

A subtree that only a running paint-only animation changes is built whole as a *unit*, so that a tick can build it alone.

**What may run on a unit: paint only.** Every running animation can say whether it only changes what its element paints:
`CssAnimations::paints_only` (every property its keyframes animate is in `AnimProp::paints_only`, an SVG attribute counts, and a name
whose keyframes are undefined or were redefined since the run read them does not), `CssTransitions::paints_only`,
`MotionState::paints_only` (its tracks that can move: one of a layout property that rests at `now` counts for nothing, one that is moving, waiting for a measurement or following layout counts) and `MotionValueStore::binding_paints_only`. Dormancy
([below](#dormant-animations-63)) uses the same classification. An animation of a layout property (`width`, an inset, a `layout`
FLIP animation, a motion value that drives a size) is never paint-only: it is built every tick with the spine above it, culled or
shown, and counted as `LayoutAnimation` in `getPatchCounters().unpatchable`. A binding of such a value that rests does not make a
tick of a loop elsewhere whole.

**Which elements become units** (gpuix, `retain.rs`). `Retain::begin_unit` decides at `enter` from the record of the build before:
everything that runs on the element paints only (`Record::paints_only`, noted by `runs_paint_only`), it is eligible, not dormant,
built in a plain context, holds at most `UNIT_MAX_ELEMENTS` (256) elements, and nothing inside it is skipped (`Kept::InUnit`).
`Retain::end_unit` confirms from the build: no exclusion, no scroller, no absolute descendant placed against a block outside it (the
root itself may be absolute: its own containing block is outside by definition), not absent, and nothing lifted out of it unless the
element is a stacking context that takes it in (an effect group, a positioned element with a `z-index`). An element over the cap is
built whole and counted (`unitsOversized`, `TooLarge`). An element that is no unit says why in `Record::refusal` (`Retain::refusal`),
which the preview turns into the `unpatchable` key. The outermost such element on a path is wrapped as
`gpui::retained(id, key of this frame, prebuilt).patchable()`, with `.lift_z(z)` when it is lifted (`unit_root`) and the `Taped` and
`on_replay_translated` wiring of a `retained_root`, and keeps its `FrameEnv` in `Retain::units()`. A layout-only pass and a deferred
build make none; the reference pass of a verified frame does, since after a patch that pass is the frame shown. A unit root keeps the
start of its build (`BuildStart`, one `Inherited` clone) for a patch to build from again, so the bound of the one-animating-node test
`motion-opacity` is `elementsBuilt + retainableRoots + unitsBuilt`.

**A lifted element can be a unit.** Below 1 an opacity makes an effect group, which gpuix lifts at z 0 into the context around it,
and a positioned element is lifted at its z-index, so a skeleton pulse, an opacity loop and the colour loop of a positioned box are
units. gpui patches such a unit when the new element is lifted as the recording was.

**An `<svg>` whose shapes run a paint-only animation is a unit.** The shapes of an `<svg>` are never built, so the svg host notes
what runs on them (`shapes_running`) as bits of its own, and `runs_paint_only` of the host asks every shape below it. A running
document is rasterised in the paint whatever its size ([below](#an-svg-is-culled-like-a-box)), so any `<svg>` is one.

## How gpui patches (`window/patch.rs`)

A frame that draws is a new `Frame` and copies every root it replays, so it costs the page. A tick that changes only how some roots
paint repaints those roots in the frame that is shown and leaves the rest as it is.

- **`retained(..).patchable()`** makes a root leave a `PatchUnit` in a per-frame map keyed by its id when it records and its
  recording is plain: not relocatable, not culled. The unit holds what the replay key lacks of the surroundings: the id stack, text
  styles, rem size, view, content mask, exact clips, offset, opacity, positioned frame, image cache and stacking contexts.
- **`Placement`** says how a root is painted. `InPlace` when no lift is open. `Deferred { paint }` when the root, or an element
  around it, is painted by a stacking context later (a root lifted by `lift_z`, a hole, or prepainted inside a lift that is open, a
  positioned or translucent box around it): the unit keeps a second set of surroundings, captured when the context paints it, and
  the `lift_z` the root declares. A patch prepaints the new element directly, so it is not lifted again. A root that says it is
  lifted under a parent that lifts nothing is painted in place and patched as one.
- **An absolute root is a unit, recorded and never skipped.** Its node is rewritten against a block outside it by
  `settle_containing_blocks`, which a frame that skips the subtree does not run, so gpui keeps such a recording as a source for a
  patch only (`Recorded::root_escapes`; every frame builds the root). `Window::root_escape` names the root's layout node while its
  recording or patch is made, so its own escapes do not count against it under a clip smaller than its block. The patch runs no
  layout pass; a moved block is caught by the bounds key. `end_unit` judges only what is below the root for an escape, so an absolute
  box inside it against the root is fine and an absolute descendant whose containing block is outside the unit still refuses it as
  `Escapes`.
- **A relocatable root is a patch unit wherever a replay or a translate puts it.** A root recorded to be put elsewhere
  (`retained(..).relocatable(overscan)`, a row of a virtual list) is `patchable()` like any other, and keeps its `PatchUnit` while its
  recording is plain but for the scene of its own (`PaintRecord::is_plain_or_relocated`: nothing handed to a stacking context). The
  unit is registered in the frame that records the root, in a frame that replays it with the key it was recorded with (`delta` zero
  and the key equal), and in a frame that replays it elsewhere (a list scrolled since) when the recording is in a region of its own
  (`Relocation::regional`: not culled, not direct), the content mask around it is the one it recorded under and the root has no scroller of its own that the user scrolls or that is scrolled (`PrepaintRecord::holds_scroller_blocking_a_move`: `user_scroll` on an axis, or an offset other than zero; an `overflow: hidden` box is a scroller that only code scrolls, so at its offset of zero it does not count). That is the state a scroll
  translate leaves a row in (`RetainedState::scrolled_to`: `recorded.delta` and the handles of the relocation moved), and a patch of such
  a root runs as it does for a translated row: the scratch frame paints the root in its region under the content mask captured when it was
  recorded, which is what a recording at its own place was cut by, puts what it painted `delta` away, and **rewrites the recording** with
  what it painted in the region (`RecordingRewrite::relocation`, `Window::relocated_rewrite`), so the translate that follows, which moves
  the recorded operations, moves the paint of the patch and not the paint before. A root that is not in that state is noted as
  *relocated* (`Frame::relocated`) and a patch of it declines as `PatchDecline::Relocated`: a mask that differs, a recording that is
  culled or direct, a scroller of its own in the root that the user scrolls or that is scrolled (a patch would have to put its thumb or the children its offset places, and a
  root registered with one would be built and declined, so it is not registered; the offset and extent of one that only code scrolls are relative to its padding box, which moves with the root, and the bounds its handle holds are moved with the recording, so the patch rewrites them: `ScrollerRecord::blocks_moved_patch`, checked where a replay registers the root and again by the patch on the scrollers it prepainted, since `scrollTop` may have been written in between), and, found by the patch, a hitbox placed by a box
  outside it, a region that no longer holds the root, or a recording that cannot be rewritten (`relocated_rewritable`). A root that was never patchable is
  `UnknownUnit`. `Window::patch_blocker` answers the same question without painting, for an embedder that would build the root for
  nothing. A patch that could not rewrite the recording of a relocatable root makes the recordings of the rows stale for the scroll
  translate: until a frame is built whole (`PatchWindow::recordings_stale`) the classifier answers `Other`.
- **`Window::request_tick`** asks for a draw with no view queued and no layout invalidated. A draw for a tick first asks the hook of
  `Window::set_frame_patcher`, which builds the roots the tick changes and calls `Window::repaint_in_place(units, cx, accept)`. That
  restores the surroundings of each unit, lays the new element out onto the nodes the recording has (the counters of a build that
  is skipped must not move), prepaints and paints it into a scratch frame with the recorded hitbox ids handed out in order, and
  compares the result with the recording: the replay key, hitboxes by value, cursors, tab stops, listener, input handler, tooltip and
  dispatch node counts, and the kinds of the operations. Then `accept` runs (the embedder compares its tape). On success the
  operations that paint differently are written over the rendered scene's, and the frame is presented only if an operation
  changed. A tick that changes no operation presents nothing. The scene's primitives are then either written in place or made
  again, see [the next item](#what-a-patch-does-to-the-scene).
- **What a patch does to the scene.** A scene holds its operations in a log and its primitives in typed vectors, sorted by draw
  order. A patch changes how operations paint, seldom where, so most patches have the same draw orders as the frame they patch.
  `Scene::patch_in_place` writes a changed operation's primitive over its slot in the typed vector, with the order it had (a
  path keeps its id too), and touches nothing else: no replay of the log and no sort, which cost the page (several million
  instructions for a 2700 operation frame) whatever the number of operations that changed. It does so when it can prove the slot
  is the right one: the scene has a map from the index of each operation to its primitive's place in the sorted vectors
  (`op_slots`), and every changed operation has the kind and the clipped bounds of the one it replaces, which is what its draw
  order depends on (an order is one more than the greatest of the earlier bounds that intersect). A sprite also keeps its sort
  position: a new atlas texture sorts among the sprites of its order, so one whose texture moved it past a neighbour is not in place.
  Anything else (a kind that changed, a primitive that is clipped away now or was, bounds that moved, an operation that is not a
  primitive, one inside an effect group or a text clip or faded flat, or a quad drawn as strips around its empty interior, none of
  which is one primitive of the root's vectors) makes the scene again with `Scene::rebuild_from_operations`, the way every patch
  did, reusing the draw orders of the log when the bounds sequence is the same. The map is worked out by that rebuild, as it
  sorts (the gather permutation of `Scene::finish`, see [the sort](syncing-upstream.md#scenefinish-sort-order-and-permutation-zed-sceners-platformrs)), and a frame built whole or one a scroll translate
  rebuilds has none: the first patch after such a frame makes the scene again and the ticks after it write in place. The
  retention verifier makes the map ahead of a patch and compares the scene a patch wrote with the frame built whole after it.
  `PatchCounters::scene_rebuilds` counts the patches that made the scene again and `in_place_primitives` the primitives written.
- **Any failure declines.** The element states go back, the layout pass ends, and gpui draws the tick whole in the same draw.
  `PatchDecline` names the reason: pending view, refresh, unknown unit, stale recording, surroundings, layout mismatch, unstable
  layout, effects, relocated, hitboxes, registrations, operations, lifts, scroll extent (the transforms that ticked would clamp a scroller's offset or move a thumb), rejected. A wrong patch is a mismatch under the verifier.
- **Counters.** `Window::patch_counters` reports patched frames, patched units and the declines by reason; `frame_work_counters` also counts the elements and primitives a patch painted, and `rasterized_glyphs`, the glyphs rasterized because the atlas missed them: a glyph of a patchable root that the content mask clips away is a pending glyph operation (compared like a sprite, never rasterized until it shows), so a patched tick of a long text behind a clip rasterizes only what shows.
- **A unit that holds the focused element is patched.** The scratch frame sets `Frame::focus`, which used to fail the registration
  check for every such unit; the unit is declined only when it gains or loses the focus.

## The gpuix patcher (`retain/patch.rs`)

Installed once per window from `render`. For a tick it takes `now` from the clock and asks `Retain::preview`, which changes nothing.
A tick is patchable when, since the last frame built whole: only time-driven ids changed (running `dynamic`, motion that runs or
ended, not yet built), each in a unit or dormant; the root revision is the same; no layout-only pass ran; no scroll animation runs;
no scrollbar is fading or thickening (`scrollbar::needs_frames`) or was painted at an alpha or thickness that the clock has since
changed, which is what the end of its hold is (`scrollbar::stale_at(now)`: the hold itself is steady, so a tick in it is patched).
Neither counts for the thumb of a list's bar that only fades (no thickening, no gutter settling): its steps are ticks that the
patcher answers by writing the thumb over the frame shown ([A step of the fade is a thumb repaint](#a-step-of-the-scrollbars-fade-is-a-thumb-repaint-s43b));
no `layout` box has a glide in flight or events to send (`LayoutFlips::needs_frames`, asked of the live
flips and not recorded); and that frame built no element that follows the clock (`Exclusion::varies_with_time`). An element with no
box (`display: none` or below one, `box_generation::is_hidden`) is skipped as a dormant one is.

The reasons it says no are `Unpatchable`:

| Key | Meaning |
|---|---|
| `NoFrame`, `LayoutPass`, `Unsteady`, `Gliding`, `ScrollAnimation`, `Edited`, `Everything` | no frame to patch, a layout-only pass ran, the last frame held an element that follows the clock, a `layout` glide is in flight or its events are to be sent, a scroll animation runs, a scrollbar fades or thickens or its hold has ended since it was painted (not the thumb of a list's bar that only fades: that is a thumb repaint), the tree was edited by something other than a restyle a patch follows (`RetainedTree::patch_barrier` is newer than the frame), everything changed |
| `Sourced` | the pointer, focus, a scroll, a custom element, a measurement, a link or a command changed |
| `Outside` | a time-driven change outside every unit that is not dormant, on an element that has a box and the last build gives no reason for |
| `Refused` | the element is no unit: `Excluded:<kind>` (`Excluded:fixed` for `position: fixed`; gpui has no root placed by the viewport, `Escape::Viewport` is declined `Surroundings`), `ExcludedBelow:<kind>`, `Escapes`, `Lifts`, `Scrolls`, `LayoutAnimation`, `TooLarge`. What runs on the element is looked at first, so an absolute element whose `top` runs is `LayoutAnimation`, and so is a tick made `Sourced` by the measurement of a layout animation |
| `Ended` | a unit whose element the last frame no longer found a paint-only animation running on, though a source still lists it, as an SVG shape that holds its end value is: a frame built whole would not make it a unit, so it is not repainted as one |
| `Hover` | a hover restyled by paint an element that no unit or patch root of the last frame built whole holds ([patch roots](#patch-roots)): the frame is built whole, and visits the roots the next hover is patched in. A row of a virtual list that the frame does not hold is no such element (`in_row_out_of_frame`, as for a restyle below): the hover follows a scroll late, so the row it leaves is usually one the scroll took out |
| `Commit` | a commit restyled by paint an element that no unit or patch root of the last frame built whole holds ([commit patches](#commit-patches)), as `Hover` does for a hover |
| `Dormancy` | the preview has no unit but elements are about to enter the dormant set or their verdicts moved: the frame settles that ([skipped content](#skipped-content-97)) |

If it says yes, the patcher steps what a frame steps before it builds (`sync_motion_states`, `sync_motion_values`, the clocks of the
dormant animations, their events) and builds each unit with `GpuixView::build_unit` from its kept env at `now`, with the retention
closed (nothing entered, recorded or tapped, `BUILD_EFFECTS` truncated, events drained, `built_at` set, no frame asked for), inside a
tape that captures: `Tape::capturing` notes the writes of a prepaint and paint without making them. gpui's `accept` is
`Tapes::same_as_recorded` for each scratch tape. On success it takes the active flags and asks for the next tick; on any decline it
returns false and gpui draws the tick whole in the same draw.

A tick declines safely: the clocks were sampled at an instant and not stepped, so the frame that follows finds the state it would
have, and each event was emitted once. The frame that ends a build asks for the next one with `request_next_frame`:
`on_next_frame(request_tick)` when units were made (`Retain::has_units`) and patching is on, `request_animation_frame` otherwise or
while a scroll animation runs. `patches_ticks` does not need a unit, so a page with none asks for ticks and counts them. Patching is
off with the retention, and with `GPUIX_PATCH_OFF` or `setPatchEnabled(false)`. The counters are listed in
[testing.md](testing.md#switches-and-counters).

The clock, a hover that only paints (see [Hover patches](#hover-patches)) and a commit that only paints (see [Commit
patches](#commit-patches)) are what a patch can answer. A hover that does more than paint, a commit that does more, a scroll, a
measurement or a click draws a full frame, and patching resumes at the next tick.

## Cases that used to draw whole

Each of these made every tick of a loop elsewhere on the page a full frame. Found with `getPatchCounters().unpatchable` and
`declines`, `getBuildCounters` and `getFrameWorkCounters`.

### An opacity run is a compositor layer from its start to its end (#81)

A loop on `opacity` used to be lifted into an effect group only below 1, and painted nothing at 0 (the scene was hidden). A loop
through exactly 1 or 0 changed the shape of what its element paints: the tick at 1 flipped the lift and declined the patch
(`Surroundings`), and the tick at 0 dropped the operations (`Operations`), so those ticks and the one after were drawn whole. It was
a bug in retention as well: a record made at opacity 1 (not lifted) and skipped (a dormant loop below the window) was handed to gpui
as a wrapper with no lift, and the build that replaced the replay when the card came into view was lifted at 0.25. zed's
`retained.rs` `request_subtree_layout` ("the root of a retained subtree is lifted as its element says") panicked on a debug addon,
and the release addon kept the stale `None` and painted the element in the wrong place of the stacking context.

In Web Animations an element with a current animation of a property acts as `will-change` of it, and Chrome keeps its compositor
layer. So an element whose `opacity` is animated is an effect group for the whole run, at whatever value it samples.

- **gpuix** (`animate_style`): `StyleDesc::animating_opacity` is set while a CSS animation that is current (active, or before its
  active phase going forward, not one that only fills), a running CSS transition, a `motion` track or a moving motion value targets
  `opacity` (`opacity_runs`). `has_effect_group` reads it, so `lift_z`, `creates_context` and `Resolved` all see an effect group at
  any sampled value.
- **zed**: `Style::has_active_opacity_animation` makes `group_effect` return a group at 1 and keeps the element's scene at 0, so the
  operations keep their shape from one tick to the next. A static opacity is as it was: 1 has no group, 0 paints nothing.
- **A run's start and end are whole frames**, as Chrome re-layers there. `Record::lift_run` says whether a build was in a run, and
  `skippable` refuses a record that disagrees with the run state now (`Kept::LiftRun`), so the wrapper of a skipped root never
  carries a lift that the build replacing it does not. Don't weaken that check: the panic above returns. A state style that changes
  the opacity (`hover`, `focus`, `focusWithin`, `groupHover`, `hasHover`) or a write changes the element's record, so it falls under
  the same rule with or without a transition. `lift_run` is also true while any run of a transform property is current, Motion's included
  ([paint-and-transforms.md](paint-and-transforms.md#retention-and-patched-ticks)).

The ticks inside a run, at 1 and at 0 included, are patched. A native loop and a CSS animation through exactly 1 and exactly 0, at
500 and 5000 nodes, patch at every tick, and nothing is declined or counted unpatchable.

### An `<input>` is retained and its caret is a tick (#74)

A page with an `<input>` or `<textarea>`, focused or not, in view or not, drew every tick of a loop elsewhere whole (`Unsteady`
at the tick rate): 4.0 ms a draw at 7.8k elements, 7.4 ms at 13k. A page with a `<code-block>`, `<markdown>` or `<diff>` did the same.
The input had no `retain_state`, so it was `Exclusion::CustomElement`, which was in `varies_with_time`, and `Plan::unsteady`
declined every tick of a page that built one. The kind was listed for the input, whose caret follows the clock; `<code-block>`,
`<markdown>` and `<diff>` have no `retain_state` either but do not follow it (the highlight is made on the frame thread and nothing
of them arrives late). The input's measure was a keyless request, which made every recording of it `UnstableLayout`.

- **The editor is retained like any element.** `TextEditorElement::retain_state` is an epoch (`TextEditorState::changed` counts
  every notify of the editor but the blink's), so what is typed, selected or scrolled rebuilds the input and nothing else does;
  focus and the window going key are already in the planner's focus bits. Its measure is keyed (`request_keyed_measured_layout`,
  `TextEditorState::measure_key`: the shaped text, runs, sizes, rows, the font generation and the entity).
  `TextSystem::font_generation` is public in zed for the key.
- **The caret is the clock's only, and the window blinks it.** The editor paints it through `Window::paint_caret` with the
  activity anchor and no phase of its own: a window with no native surface shows it as a layer of the compositor that blinks it,
  or draws it lit and transparent in a present of its own, so a blink is no frame of the page at all ([editing.md](editing.md#painting-the-caret),
  [frames-and-wakes.md](frames-and-wakes.md)). The rest of this entry is the fallback, for a caret `paint_caret` cannot give to
  the window (it returns `true`: a composed window, a platform that cannot leave a quad out of a frame, an effect group or text
  clip around it). `CustomElement::follows_clock` notes `Dynamic::Blink`, an own, paint-only kind, so a focused
  input is a unit unless a layout animation also runs on it. The blink is a timer aimed at the end of the phase (`keep_blinking`,
  from the activity anchor on the executor's clock, not a 500 ms loop) that calls `Window::request_tick` instead of notifying, and
  `paint_caret` paints the caret in the phase it is in at paint time, in no colour while off, so a patch has the operations of the
  recording. An unfocused input, or one in a window that is not key, has no source at all, and a caret the window blinks has no
  timer and never sets `clock_due`.
- **A tick of another loop does not build the input.** `CustomElement::clock_due` says whether what follows the clock changed since
  it was painted: the phase's timer sets it and the paint clears it. `Retain::between_changes` leaves an element whose only dynamic
  is `Blink` out of the touched set while it is not due.
- **A caret nobody sees asks for no frame.** The timer is armed by the paint of the editor (`TextEditorState::keep_blinking`),
  only while the window is key, the caret is shown, its box meets the content mask and the bounds of the editor (the prepaint
  checks this) and `paint_caret` returned `true` or `caret_needs_ticks()` says the last presented frame had a caret to tick (a patch paints the editor outside the group around it); a paint that finds otherwise drops it (`stop_blinking`). `render` only
  notes the focus coming. An input scrolled back into view arms again in the frame that moves it.
- **`<code-block>`, `<markdown>` and `<diff>` left `varies_with_time`.** Nothing else read it for custom elements.
- **A virtual list and its rows left `varies_with_time` too (r52).** A `<virtual-list>` beside the input (the search box of a mail client) made the frame before it unsteady, so every blink was a whole frame that rebuilt the visible rows (2.4 ms in a `sample` profile). A list is painted as the frame that built it left it: its rows are measured in that frame, and a scroll, a new window of rows or an animation in a row is a source of its own (an animation in a row is `Outside`, since no unit holds it). Test: `animation-frame-work` "blinks in patched frames that build the input alone beside a virtual list".
- **A list that was scrolled, and a row under the pointer (r53).** A scroll asked for a frame at every vsync of the scrollbar's hold and fade, which queued the view dirty and made gpui decline every blink (`PendingView`); the hold asks for none now ([scroll.md](scroll.md#scrollbars)). A row the pointer was over was `Outside` at every tick: the hover that changed it put the row on the spine of the frame, and no build ever enters a row (the list builds them in its layout, whatever the window holds), so it stayed in `unbuilt` for good. `RetainedElement::is_built_by_ancestor` is true below a `<virtual-list>`, so a row is not kept there. A row is entered now, in a session of its own ([retention.md](retention.md#rows-of-a-virtual-list)) outside the walk of the frame, and the spine still reaches it: it is built because the hover changed it. Tests: `animation-frame-work` "blinks in patched frames that build the input alone beside a virtual list scrolled by a wheel / scrollTo, while the scrollbar holds / after the scrollbar has faded"; `retain.rs` `a_changed_row_of_a_virtual_list_is_not_left_unbuilt`.

A loop beside a focused or unfocused `input`, a `textarea` or an input out of the clip went from 4.0 ms and 27.5% of a core
(`Unsteady` 67.5 a second) to 0.8 to 0.95 ms and 6% at 7.8k elements, the same as the page without an input (0.97 in the same run),
with every tick patched. At 13k elements 7.4 to 0.34 ms; at 1306, 1.16 to 0.34 ms. The blink is a patched frame that builds the input
alone.

### An editing host's caret is a tick

The caret of a focused `contenteditable` (a collapsed node selection, [editing.md](editing.md#painting-the-caret)) blinks as an `<input>`'s does, and is the same kind of tick, with no custom element behind it: the paragraph that holds the caret is the unit.

- **The holder notes `Retain::blinks`.** `paragraph_content` (and the empty-line arm of `build_plan`, for `<p><br></p>`) calls it for the container whenever it holds the caret, shown or not, so the container is `Dynamic::Blink` and, with nothing else running on it, `paints_only`: a unit of its own, whose tick builds it and what is in it and nothing around it.
- **`Sources::clock_due` asks the editing caret.** `EditingCaret::due(id, shown)` is true for the container that painted the caret last when the blink changed phase since (the timer sets it, the paint clears it), or when it painted the caret shown or hidden and the caret is the other now: focus coming or going and the window going key reach a paragraph that no change touched, which `Retain::between_changes` would otherwise leave as it was painted.
- **The caret is painted in both phases** (in no colour while it is off), so a patch has the operations of the recording; while it is not shown no quad is painted, and the frame that shows it is built whole.
- **The first change of phase is a frame built whole.** A frame that replays the holder builds nothing, so it is a unit only after a build that finds the record the first note made: the tick of the first phase builds it, whole, and the ticks after it are patches. Test: `editing-caret.test.tsx` warms one phase first.
- **The blink clock is restarted before the patcher builds too.** `GpuixView::sync_editing_caret` runs at the start of `build_units` as well as before a frame built whole, so typing in the off phase paints the caret lit from the edit and the task is aimed at the phase that starts there.
- **A caret nobody can see asks for none.** The task that waits for the end of the phase is armed by the build of the holder, only while the caret is shown (the host has focus, the window is key), and dropped whenever the selection changes. A caret scrolled out of view still ticks: a patch of one paragraph, not a frame.

Test: `editing-caret.test.tsx` "blinks in patched frames that build the paragraph that holds the caret and nothing else".

### Typing in an editing host

A character typed into a `contenteditable` is one `setText` and the `setNodeSelection` in one batch, and the frame it asks for is, in an editor a person types into, a frame built whole that retention keeps cheap. Measured by `editing-keystroke.test.tsx` with 50 paragraphs, per character:

- **A host that is a scroller, with the caret in view, is a frame built whole: 1 layout pass laying out 2 nodes (the edited paragraph and its text), 5 elements built, 49 skipped, and no patch tried** (nothing is declined). The paragraph that holds the blinking caret is `Dynamic::Blink` ([above](#an-editing-hosts-caret-is-a-tick)), so what is built under the host runs, and `end_anchor` refuses a host with `own.dynamic`: the host is no anchor, and a frame with no anchor or box root to follow the change has no patch to try. The same host in `<p>text</p>` and `<p><span>text</span></p>`.
- **An auto-height host with no box root above it** is the same frame, 5 built and 49 skipped, for the reason a frame has no root to patch (`RetainedTree::structure_attributed`). With a box of a definite size above it, the edit is one relayout patch of that box (2 nodes, 52 built).
- **A `<textarea>`** is a frame built whole that builds 4 and sends nothing to the tree.

The whole frame is the cheaper one, and that is why it is left as it is. A relayout patch at a flat host root (one whose many children are small and box-less, as paragraphs are) builds, lays out and paints every child, where the retained frame builds 5 and replays the rest. Measured on a host of N paragraphs, per key: with the patch off (the retained whole frame) 426 us at 50, 1.6 ms at 500, 2.9 ms at 1000 and 5.8 ms at 2000; with the patch on 835 us at 50, 3.2 ms at 500 and 6.1 ms at 1000, so the patch is 1.7 to 2.1x slower for N up to 1000. Past `ANCHOR_MAX_ELEMENTS` (1024) a host is no anchor whatever it holds and the cost is the retained frame's alone. Letting `end_anchor` accept a host whose only dynamic is a caret was considered and rejected: it would move typing from the faster path onto the slower one. A patch at a root with many small box-less children losing to the retained frame is a question for the patch policy in general, not for typing.

- **The one fixture that patches a scroller host is not what a person does.** A host scrolled before its first frame, so that the caret's paragraph is culled when the frame built whole records the host, has nothing running in it and is an anchor: one relayout patch that lays out 2 nodes and builds 51 elements (the host and its 50 paragraphs, because a patch builds its root flat). The same scroll offset applied after the first frames, as a wheel applies it, is the frame built whole above even with the caret out of view. The test keeps it as its own case, named for what it is.
- **A patched key into a host that is itself a scroller is a verifier mismatch on its first typed character** ("a patched frame differs from the frame built whole ... did not record the root"), for the keydown and the platform's text input, and not for `simulateEditingInput` or an input method's commit alone, in the same host. A plain re-render of the same scroller is clean. Not diagnosed; the keystroke case above is the one that reaches it, so it is skipped under `GPUIX_RETAIN_VERIFY` and the caret-in-view fixtures, which are not patches, run under it.
- **`simulateKeystrokes` draws the keydown's patch whole** in the keyup it sends in the same call: any simulated input draws the window as it ends, whatever is pending. A live window draws once per display link, so the keydown, its frame and the keyup are three steps there, as the test sends them.

Test: `editing-keystroke.test.tsx`.

### A loop under a positioned or translucent ancestor, or on an absolute element (#75)

A colour or stroke loop on a text or an `<svg>` under a `position: relative`, `absolute` or `opacity < 1` wrapper drew every tick
whole (`UnknownUnit` at the tick rate), and so did a loop on an element that is itself `position: absolute`: 3.1 to 3.9 ms a draw at
7.8k elements, 5.3 to 6 ms at 13k. The cause was in gpui. `capture_patch_unit` recorded a unit only for a static root with no lift
open, and for a lifted root with exactly one open lift in a lifting context, so a root prepainted inside any open lift (gpuix lifts a
positioned box or an opacity group, `lifts_open >= 1` while it is prepainted) recorded nothing, and `try_repaint_in_place` declined
it. For the element that is itself absolute, gpuix refused it as `Escapes`, since gpui kept no root placed by a box outside it. The
fix is `Placement` and `Recorded::root_escapes` above.

Draw ms at 3000 nodes (7805 elements, release addon), before to after: text under `relative` 3.29 to 0.36, under `absolute` 3.10 to
0.40, under `opacity < 1` 3.22 to 0.40, itself `absolute` 4.36 to 0.38; `<svg>` under `relative` 3.44 to 0.23, under `absolute`
3.85 to 0.23. The absolute text was 30% of a core and is 3%. At 5000 nodes (13005 elements) a text under `relative` and one that is
itself `absolute` went from 5.28 to 0.34 ms. A page with a `relative` header wrapper: a colour loop 3.45 to 0.67 ms at 500 nodes,
2.59 to 0.41 at 2000 and 8.89 to 0.43 at 8000 (64% of a core to 3%); the stroke loops likewise. Every tick is patched and `declines`
is empty. A `width` or `top` loop there is still drawn whole, and now says `LayoutAnimation` at the tick rate where it said nothing.

### A motion value is touched when it can have changed (#76)

A motion value bound to a box drew whole for four reasons (a visible paint-only binding already patched; an `<svg>` stroke is reached
through the `color` of the `<svg>` and `currentColor` strokes, since a motion value binds to a style property and never to an
attribute of a shape):

- A box bound to a value that rests was built by every tick of a loop beside it (50 resting boxes: 51 elements built a tick, 1 alone).
- A width, left or top bound to a value that rests made every tick of a loop elsewhere whole (`LayoutAnimation`, 8 of 8).
- A paint-only value bound to a culled element requested a frame every vsync, drawn whole (`NoUnits`, 764 primitives replayed),
  where a CSS loop there asks for none.
- A script's `mv.set(v)` from a `requestAnimationFrame` loop, or from the `change` of another value, was a whole frame at each
  write (`PendingView`).

Every element with a `motionValues` binding carries `Dynamic::MotionValues`, and `Retain::preview` touched all of them at every tick,
moving or resting. The end of a frame asked for a tick whenever any bound value moved (`MotionValueFrame::active`, one tree-wide
bool), which never reached the dormant branch. A write went through `Repaint::MotionWrite` to `notify_paint_only`, which queues the
view.

- **A resting binding is not touched.** `MotionValueStore::binding_due` says whether a binding can show otherwise than the frame
  that built its element did: a value it binds was moving by itself when that frame sampled it (`frame_moving`), or it, or a value
  it is computed from through transforms and followers (`MotionValues::follows_any`), was set, jumped, animated, stopped or
  controlled since (`written`, cleared by `frame`, which a frame built whole and the patcher's `step_clocks` both run). It goes
  through `Sources::clock_due` beside the caret's, and `Retain::between_changes` leaves an element whose only dynamic is `Blink` or
  `MotionValues` out of the touched set while it is not due. One that also runs an animation is touched by every tick.
- **What the values ask of the frames is per element.** `MotionValueStore::demand` is `Frame` when a value bound by an element that
  is not dormant (or read by a drag) moves, `Dormant` when only dormant elements bind it or only a listener reads it, `Idle`
  otherwise. `Dormant` arms the dormant tick when a listener needs one ([wake times](#wake-times-90)).
- **A paint-only write is a tick.** `Repaint::invalidate` asks for one (`Window::request_tick`) when `GpuixView::patches_ticks` and
  `MotionValueStore::writes_paint_only` hold; `animate`, `stop` and the controls take the same road, so the frame that starts and
  the frame that ends a run are patches too. The layout stays current, so a read of bounds before the frame lays nothing out. A
  write that can move a box still invalidates layout and is drawn whole, and with `GPUIX_PATCH_OFF` it notifies as before.

Counted, not timed: 50 resting bound boxes beside a colour loop build what the loop builds alone (1 element a tick, from 51); a loop
beside a resting width, left or top patches every tick; a bound colour, background colour, spring or range transform out of view in
a scroller, or among 5000 nodes below the window, draws no frame in 24 ticks and sends one `change` per tick; a `color` written
every frame at 500 and 5000 nodes is patched at every write with the work of the loop.

### An `<svg>` is culled like a box

Every custom element called `Subtree::block`, so an `<svg>` and everything above it could never be culled, `Dormancy::holds` never
saw it culled, and a stroke loop on a card nobody sees was built every tick. A document over 4096 bytes or 128 x 128 px was
rasterised by a job, which a patched tick would start and then show the image of the tick before, so a running one was
`Exclusion::Svg` and every tick of it was drawn whole. Now:

- **The ink of an `<svg>` is its box.** It draws one image fitted to its box, `overflow: visible` included, so `build_element` takes
  `Subtree::of_element(empty, style)` for it in place of `block` (the box plus what its own style adds) and the element calls
  `cullable`. In a culled subtree its canvas makes no image and starts no job (`SvgPaint::note_culled`; `retain_state` is 1 after
  such a paint, so an `<svg>` never shown is not an unsettled raster).
- **The shapes sleep with it.** A shape is never built, so a running shape used to be named in `Sources::motion`, which `holds`
  could never find culled. `running_motion` names the `<svg>` (`svg_tree::host_of`), and the clocks of its shapes enter and leave
  dormancy with it (`with_shapes`), so `animationiteration`, `animationend` and `getAnimations()` of a shape come at the ticks of a
  shown one.
- **A running document is rasterised in the paint, whatever its size** (`CustomElement::shapes_run`, `Key::in_paint`), so
  `draws_changes_at_once` holds and its ticks are patched. A static large `<svg>` keeps the job. The rasterisation moves from a
  background thread to the frame, which the whole frame it replaces paid in waiting for the job as well.

Per tick, test renderer, release, median of 30, before to after: a 200 x 200 `<svg>` with one running circle 0.53 to 0.11 ms on 500
nodes and 4.30 to 0.12 ms on 5000; 400 x 400 0.73 to 0.29 and 5.85 to 0.28; 400 x 400 with 40 running shapes 4.11 to 3.80 and 7.83
to 3.73; 800 x 800 with 40 shapes 7.36 to 5.94 and 10.97 to 5.91. None was patched before; 39 of 40 ticks are after (the first
records the unit). Below the window or clipped out of a scroller, 200 cards with a stroke loop on an `<svg>` of any size make the
idle tick and the hover frame of 0 cards.

An `<svg>` whose paint would start a job (`Unsettled::Stale`, a document or colour that a paint would start a job for, which a replay
would not) is whole for one frame: its `retain_state` is `None`, so the frame before that paint is unsteady. The job's result arrives
as a frame of its own and the ticks go on after it.

### An `<svg>` waiting for its raster, and motion under `display: none`

A page with a thinking indicator (a text that shimmers and a glyph that morphs its `d`) drew every tick whole (2358 elements, 1240 x
780, 75 Hz, 8 s, release addon: 68 draws a second, none patched, 6.3 ms a draw, 40 to 44% of a core), and the tile of the indicator
alone (47 elements) patched 63 of 68. Turning off either loop alone changed nothing, turning off both drew nothing, so the page held
every tick whole for as long as anything on it ticked. Two things on the page that nothing draws:

- **An `<svg>` that had not painted an image was unsteady.** `SvgElement::retain_state` was `None` (`Exclusion::Svg`, one of the
  kinds that `varies_with_time`, so `plan.unsteady` and `Unpatchable::Unsteady` for every tick) whenever `SvgPaint::paints_in_place`
  was false: before any paint had made an image, while a job ran, with a result in the inbox, and with a big document or a colour
  that the image shown was not. A box with no area (`width: 0`, a big document with `height: 0`) is never painted (`paint_svg`
  returns before `SvgPaint::image`), so its state stayed `None` for as long as it lived and every frame that built the page recorded
  the page as unsteady.
- **Motion under `display: none` was outside every unit.** `Retain::preview` named an element something runs on that no unit holds
  as `Outside`, also when it has no box (`display: none` or below one: no build reaches it and no frame paints it). The closed
  dropdown and the cards that are not shown ran a motion or had been built with a value, so every tick of the page was declined for
  them (`Outside` 64 a second).

The fix:

- **A waiting `<svg>` has a word in its state.** `SvgPaint::unsettled` says which of `Unsettled::{NeverPainted, JobRunning,
  ResultWaiting, Stale}` holds, and `retain_state` gives a word per waiting state (2 never painted, 3 job running, 4 its result
  waiting for the next paint). Nothing a replay of the last paint draws differs while it waits, and the arrival changes the word,
  which `compute_deltas` finds as a changed custom element and builds that `<svg>` once: the arrival draws one frame that is not a
  tick, and ticks go on after it. Only `Stale` stays `None`.
- **An element with no box is not outside a unit.** `Retain::preview` skips it as it skips a dormant one.
- **`getRetainDebug` says why.** `exclusionWhy` names why a built element excluded itself (`CustomElement::unretained_because`; for
  an `<svg>` the `Unsettled` name), and `outside` lists the elements ticks were declined for as outside every unit, with their record,
  their refusal and whether they are hidden or unbuilt (`[d:none]` in their labels).

That page went from 68 whole draws a second (`Outside` 64 a second), 6.1 ms and 42% of a core to 63 of 68 patched (the rest are the
word roll's layout animation, `LayoutAnimation` 4.2 a second, and `Edited` 0.4 a second) at 4.0 to 4.2 ms and 28%. The first draw
that notes a blink after a focus is whole (it cannot also be the unit, counted `Outside`); the blinks after it are patched. The sweep under [what a patched tick still walks](#what-a-patched-tick-still-walks) measured the same page again: across both runs it went from 68 whole frames a second at 6.1 to 6.3 ms and 40 to 44% of a core to 63 patched of 68 at 3.3 to 4.2 ms and 21 to 28%.

### An idle `layout` box (#117)

A looping opacity animation beside a `motion.div` with `layout`, `layout="position"` or `layout="size"` that never moves drew every
tick whole: 0 patched and 150 whole in 150 ticks, against 150 and 0 for the same page without the prop. Two causes, which show as two
reasons:

- **`Unsteady`** (FF's `queued-stack`: 674 in 10 s, 25 to 29% CPU against 9.7%). Every `layout` element built is
  `Exclusion::LayoutAnimation`, and that exclusion was in `varies_with_time`, so the plan the frame recorded was unsteady for as long as
  the box existed, whether or not a glide ran. The glide is not a property of the build: it starts in prepaint, at a frame that finds
  the tree changed and the box moved, and a tick (whose revision is the plan's) can never start one. So a plan no longer carries it.
  `Retain::preview` is told whether a glide is in flight (`LayoutFlips::needs_frames`): a box with a track that has not run out, an
  event not yet sent, or a drag (a `dragOffset` box with the pointer on it, or with one of its values written since the last
  frame sampled them: they reach a box that is not bound to them, and nothing else tells a tick that a drag started, moved or ended;
  see [a `dragOffset` box](#a-dragoffset-box-beside-a-loop)). The tick is then `Gliding` and is drawn whole, which builds the box and steps its track. The frame that steps the glide to its
  end puts `layoutAnimationComplete` in the store, and a render sends it, so the next tick is whole as well (`events` not empty), and the
  one after patches. A box with no box of its own (`display: none`) is stepped by nobody and does not count. A box that glides later
  starts as it always did: the commit that moves it is a tree edit (`Edited`), that whole frame builds it (it is excluded, so it is
  never skipped), and its prepaint starts the glide from where it was shown.
- **`NoFrame`** (the repro: 200 bars of 80 by 4 beside the loop). The excluded box makes every ancestor not eligible to be skipped, so
  the page held no root worth skipping (each bar is a root of one element), the back-off took the page for one that gains nothing from
  being recorded, and recorded one frame in nine: the plan was forgotten between them, and the records with it, which the units
  of the next frame are chosen from (`begin_unit`), so the page never had one. An element a tick could patch (something runs on it
  that only paints, and nothing refuses it) is now a candidate as an element a frame could skip is, so the page is recorded
  (`finish_session`). The pages where this shows are the ones that can skip nothing beside a loop; FF's, with large cards, was
  `Unsteady`.

A box that is itself animated (`layout` and `animate` on one element) is not a unit, as before (`Excluded:layout-animation`), and an
ancestor of a `layout` box is not one either (`ExcludedBelow:layout-animation`); only the neighbours stopped paying.

### A `dragOffset` box beside a loop

A `Reorder.Item` (a `layout` box with `dragOffset`) beside a looping animation drew every tick whole, held or not (150 whole and
0 patched in 150 ticks, 0.80 ms a tick against 0.52 for the same page patched), because `needs_frames` counted every such box as
dragged for as long as it existed. It now asks about the drag itself (`drag_moves`):

- the box was last shown dragged (`Flip::dragged`), or its `active` value read above one half at the last frame that sampled it, or
- a script wrote one of its three values, or a value they follow, since the last frame sampled them (`MotionValueStore::any_written`).
  The press, the moves and the release are all writes, so the tick that follows one is whole and steps the box with the new values;
  the tick after a press that no frame has sampled yet cannot show a stale box.

A box nobody holds asks for nothing, and the loop beside it is patched as on a page without the box (150 of 150). While the box is held
the ticks are whole (the drag is not patched: the box is a translation of its projection, built by every frame, and its values are not
bound to it, so there is no source a tick could carry), 0.69 ms a tick; the release frame is whole, the glide back to the slot is
`Gliding`, and the ticks patch again after its `layoutAnimationComplete` has been sent.

## What a patched tick still walks

A patched tick should cost what its units cost, and one on a page with many motions did not: 4.11 ms on average (median 4.27) against
1.92 (median 1.55) for the tile alone in the same run, where both patch the same units (10.5 built a tick, with 10.5 elements, 69.5
prepainted and painted, 10.5 primitives and 40 layout nodes reused). A sample of the release addon found the rest in three walks
over the page, each in something that did not move.

| Walk | Share of a patched tick | Grows with |
|---|---|---|
| `sync_motion_states` (half of it `parent_inherited` walking each motion's ancestors, the rest comparing each motion's source with its last) and `running_motion` | 26% and 5% | the motions on the page |
| `Scene::rebuild_from_operations` (every primitive of the frame put in the scene's bounds tree again) | 22% (95% with 1000 boxes in view) | the primitives in view |
| `step_clocks` sampling and parsing the bindings of every element that binds a motion value, and `preview` parsing those of every element last built with one (`binding_due`) | 52% with 1000 bound boxes, 18% in `preview` | the bound values on the page |

- **A tick steps the motions that move.** `GpuixView::sync_motions` notes the motions that moved and the `MotionInputs` of what a
  sync reads but the clock: `structure` is a hash of the tree and its revision, appearance, viewport and measurements, beside the
  hover chain, the press chain and the focus-visible element. `step_motions` (a tick) steps only the moving motions while the inputs
  are the same, and all of them when they are not or when a measurement waits for a frame to take it. A motion that moves at a tick
  moved at the one before, since an animation is active from its start (its delay included) until it ends, and only a change of
  what a sync reads starts one. `preview_tick` takes its running motions from the same list. `getBuildCounters().motionsSynced`
  counts the motion elements a sync read.
- **A frame built whole syncs the motions it builds.** `sync_motions_for_build`, called by `render` (whole and layout-only passes),
  does the full sync when `structure` changed. Otherwise it steps what a tick steps, except the moving motions whose element has
  no box in the pass about to be built (under `display: none`, or under a host that skips and that the pass does not force,
  `is_hidden_before_build`), which wait for their wake. Where the build could decide otherwise (a `display` an `@container` folds,
  a skip a read forces) the check says "has a box". A hover, a press or a focus-visible change reaches only the motions whose
  element, or the ancestor that controls their variants, flipped, and syncs those whether they move or not. Hosts a layout-only
  read forces count as built. `build_virtual_child` steps the moving motions of its row and does not sync the page; a gesture
  change in a row's draw is a full sync. A hover over a page of 401 resting motions syncs 1 a frame (2 with a `whileHover`), where
  a whole frame synced all 401.
- **A tick makes its scene again from the draw orders it had.** A draw order is one more than the greatest of those of the bounds
  inserted before it that intersect it, so it is a function of the sequence of bounds a scene took, and a patch changes how
  operations paint, seldom where. A scene keeps the bounds and the order of each insert since `clear` (`order_log`, and the log of
  each group it ended, by the id it has in its build), and `rebuild_from_operations` compares the bounds it inserts with that log:
  while they are the same, in the same sequence, it takes the orders from the log and does not ask the tree (zed
  `Scene::insert_bounds`). A sequence that is not the one reused (something moved, a quad that gained a background and lost its
  strips, a group that faded out) is rebuilt with the tree, after the insert that found it, and the tree a rebuild did not fill is
  made from the log when something is inserted afterwards. `getFrameWorkCounters().boundsInserts` counts the orders worked out with
  a tree. The comparison of what an operation paints with its recording (`PaintOperation::differs_from`) used to format both through
  `Debug` to two strings for every operation of every unit, 8% of a tick of the tile; it formats the recorded one once and writes the
  other through a comparison that stops at the first character that differs, which is early for what changes (a colour, an opacity).
  The answer is the one of comparing the two strings. A kind whose fields are all compared (`fields_equal`: `Quad`, `MonochromeSprite`,
  `StartLayer`, `WidenGroups`) answers "differs" from its fields too and does not format: the hover crossing of the mailbox, whose
  every changed quad took the debug form, went from 3.65M to 3.46M (median of the crossing, two runs each).
- **A tick samples the values that move and parses no binding.** `MotionValueStore::step` samples again what moved by itself when it
  was last sampled (the values elements bind and the ones read for a drag) and the values a write since can have changed, and leaves
  the rest as the frame left them, since only time and a write move a value. A tick does that while the bindings, appearance and
  viewport are the ones the last frame sampled (`GpuixView::step_values`, keyed on the tree and its revision as `step_motions` is),
  and a frame samples them all (`sync_values`). `BindingIndex` holds the bindings parsed once per revision of the tree, by element
  and by value: `value_demand` asks only the elements bound to a value that moves, and `preview` and a frame ask `element_due` of
  it. `getBuildCounters().motionValuesSampled` counts the values sampled for the elements that bind them.
- **A patch asks for the roots it touches, not for every root or every registry entry.** On a page of 10000 live rows a header
  edit, a hover and a row edit cost 9.1M, 3.4M and 6.3M instructions against 2.2M, 1.5M and 2.2M at 1000, and the growth was
  walks over what did not change: the text registries (`Layered`, `tape.rs`) drained and rotated the tail of a window-long vector
  and asked every entry whose list it was (`replace`), `publish_captured_text` compared the key of every entry, and `preview` and
  `Retain::unit` walked every root of the frame. A registry keeps where each list wrote (`placed`, and `placed_pending` for the
  replays it holds unexpanded), made when a patch first asks and kept while patches write as many entries as they take out
  (`replace_runs` then overwrites in place); a push, an expansion, an `order_by_rows` that has to move writes or a patch that writes another number makes it
  again. `CHILDREN` is `PARENTS` the other way round, so the lists a root holds are found from the root. `Plan` keeps each list of
  units with their position (`UnitList`), and `preview` looks up the few ids it touches. 10000 rows, a1 / a2 / d: 1.44M / 1.68M /
  1.33M (1000 rows: 1.44M / 1.67M / 1.34M). Still made again by a frame that moves rows when what its rows wrote is not in order (`order_by_rows`; the section on roots that leave and
  come into a `div` scroller says when): the first patch
  after a wheel tick pays one pass over the registries (a4 at 10000 rows is 6.2M against 2.2M at 1000).

Patched ticks alone: the showcase page went from mean 4.11 to 1.82 ms (median 4.27 to 1.18) against 1.92 (median 1.55) for the tile
alone, so nothing of the page is left in it. At window scale 2, which is what the machine gave for the sweep, the patched tick is 3.05 ms against 3.06 for the tile alone. Over a full sweep at window scale 2 the showcase went from 4.0 to 4.2 ms a draw and 28%
of a core to 3.3 to 3.7 ms and 21 to 22%, and the same page without the shimmer from 2.8 to 3.1 ms and 19 to 20% to 2.0 ms and 13%.
Beside a loop, median per patched tick over 300 ticks: 1000 plain boxes in view 1.87 to 0.125 ms; 1000 resting bound boxes 2.39 to
0.21 ms (none 0.05).

What is left is the cost of the units themselves. A `motion.path` that morphs `d` is a new document every tick: it is parsed again
(usvg `parse_svg`, about 5% of a patched tick of the tile), rasterised in the paint, and the atlas makes a Metal texture for it and
releases the one of the tick before (`PlatformAtlas::get_or_insert_with` and `drop_image`, about 14%, IOGPU calls). The tick is
patched, and costs what the unit does. And what a unit paints is still compared with its tape through strings: the operations stop at
the first differing character, the entries of the tape are still formatted whole (about 14% of a tick of the tile, with the
operations, before the operations changed).

## Dormant animations (#63)

200 cards clipped out of view, each with a colour loop, cost an idle tick 4.86 ms against 0.09 ms for the same page with no loops,
and built 403 elements (0.16 ms with patching and dormancy, against 0.08 ms with none). Chrome paints nothing for them. A hover over a sidebar beside 5000 such cards took 37 to 43 ms against 0.4 to
1.5 ms with none. Two causes: a CSS animation steps only in a build, so every culled animated card was built (2 elements) with the
spine above it each tick, for a result that nothing draws; and a hover frame replays every card of a scroller, at a cost per element
and not per root (about 8 µs for each card nobody sees, 1.2 µs an element, with flat counters; the profile put it in ids that missed
the pointer compare and fell to `SmolStr::eq`, about 30%, the loop that moves nested roots, `Frame::finish` moving the element
states, `reuse_subtree`, and gpuix's tape writing each replayed root into the registries).

Nothing is built or drawn for an animation nobody sees.

- **An element is dormant** when everything that runs on it only changes what it paints and the last frame that reached it walked it
  culled (`ElementBounds::culled`, taken from `Window::is_culling` in the prepaint of the layout probe (`automation::read_layout`) and written
  through the tape like the rest of the box, so a replayed root republishes it; a verified frame leaves it out of what it compares,
  since a root kept near a scroller's clip is walked culled when it replays an old recording and unculled when it is built whole).
  `Dormancy::holds` decides it from live state: culled, no span, no `layout`, and the animations, transitions, `motion` and
  `motionValues` of the element paint only. An `<svg>` can be culled and so can sleep, with its shapes. `Dynamic::Spliced` keeps the
  children of an animating `display: contents` element out of it. A dormant element is left out of `changed`, so its ancestors leave
  the spine and the root around it replays. A culled recording cannot replay at a place that is not culled (`ReplayKey::culling`),
  so a card that shows again is built late with the clock of that frame, and the colour it shows is the current instant's.
- **A dormant element costs a frame nothing while nothing about it changed.** `Retain::dormant` is a persistent map (element, the
  kinds running on it) kept out of `dynamic`, so `compute_deltas` asks `Dormancy::holds` only of what is not asleep. An element
  sleeps until something can have changed its answer: a build that reaches it (`finish_session` notes it in `woken`, and the next
  frame that begins asks again, so the frame that built it still sees what the frame before found), or what `holds` reads that no
  build of the element tells (`Sources::verdicts`: the keyframes registry's epoch, the tree's count of re-parentings, the viewport),
  which asks every sleeper again. A frame that does not record (retention off or resting, planning off) lets them all go, and a
  destroyed element is let go by `prune`. What `holds` reads of the tree (a span, an SVG element, a `layout` element, a
  `motionValues` binding that moves a box, the shapes an `<svg>` draws) is `PaintStatics`, kept per element while its
  `subtree_revision` and its parent are the same and pruned when the map doubles.
- **Their clocks advance without a build.** `CssAnimations::advance_clock(id, now)` and the same for transitions move the runs to
  `now` as the first half of a frame does (`Run::tick`, shared with `advance`), report iterations, ends and finishes, and note
  whether a run still moves. A dormant run is not ticked until something can be due: `Run::quiet_until` is the next of the start,
  the next iteration boundary, the end and the finish, less a millisecond (an hour for a held clock; nothing for a run going
  backwards or a `play()` waiting for a frame). `CssAnimations::advance_dormant` ticks from a due queue (a heap by `quiet_until`,
  one live entry per element) and from a list of elements to look at in the next tick whatever it says (new, touched by a build or a
  command, a run that cannot say when it is due), so a tick visits the runs whose boundary has come. `animationiteration`,
  `animationend` and the finish events come at the frames a tick of every dormant element would give them. Dormant transitions are
  looked at only while one runs. `Retain::take_dormant_moves` tells the renderer who fell asleep and who woke, so the two stores
  keep their dormant set by `enter_dormant` and `leave_dormant` instead of being given the whole set every frame.
- **A tick that has only dormant work draws and presents nothing.** `GpuixView::dormant_tick` is a `Window::on_next_frame` callback,
  armed when a dormant source has something to tell ([wake times](#wake-times-90)). It moves the runs and transitions to `now`,
  steps native motion, emits the events and sets `built_at`, so `getAnimations()` reads the instant of the tick, and it does not
  notify the view. A patched tick moves the dormant clocks the same way before it builds its units.

A hover over 5000 cards clipped out of view with colour loops went from 37 to 43 ms to 3.0 ms (0.4 ms with no cards), and an idle
tick of them takes 0.00 ms. The remaining hover cost scales with the roots a frame replays, at about 0.5 µs a card; see
[retention.md](retention.md).

**What is dormant is narrower than what is culled.** A span, a `layout` element and a child spliced out of an animating
`display: contents` element are not dormant, and neither is a card in the overscan of a scroller: it is recorded in a region wider
than the clip and is not walked culled, so its loop is built as a visible one's. An element whose `opacity` is animated is not culled
in a scroller either (it is built every tick there as well), so a bound or animated `opacity` is not dormant. A positioned `<svg>`
still blocks culling, so it is never dormant and the offscreen cost of its loop is what it was. An `<input>` still blocks culling:
its key and input handlers are registered by its prepaint and paint, which a culled subtree does not run, so a focused input
scrolled out of view would stop taking text. It is never dormant, and an input outside the clip is prepainted, but it arms no blink
and asks for no frame while its caret cannot be seen.

## Wake times (#90)

A looping `motion` animation on culled content used to run `dormant_tick` at every display frame, and each run synced every motion
on the page (`sync_motions`, `parent_inherited`) though nothing was drawn: about 3.5% CPU per loop. A loop under `display: none` was
worse, since it is not dormant: every tick was a whole frame (60 built frames and 4800 motions synced over 60 ticks of 40 cards). A
culled CSS loop and a culled bound motion value ran a tick at every frame too, and a patched tick beside a visible loop stepped
every culled motion.

Chrome runs an animation on content it does not show without painting for it, and one that reports nothing (a loop with no
listener) is not run at all until it is visible: what it shows is a function of the time. So a dormant source says when it next has
something to tell and the window asks for no more.

- **A dormant source says when it next has something to tell** (`dormant_wake.rs`): a `Wake` is `Never`, `NextFrame` or
  `At(instant)`, merged by the earliest, and `GpuixView::wake_dormant` asks for no more than that. `NextFrame` (and an `At` that has
  passed) queues the frame callback of `dormant_tick`; a later `At` holds an executor timer for the wait that then queues it;
  `Never` drops the timer and asks for nothing. A new wake replaces the timer in place. The end of a frame, of a patch and of a
  dormant tick all go through it (`GpuixView::dormant_clock_wake` merges the CSS animations, transitions and motion values; the
  motions' wake comes from the split below).
- **`MotionState::wake`** is `At(end)` for a timed tween or keyframes (delay and finite repeats counted), `Never` for a repeat
  without a count, and `NextFrame` for a measurement that is pending. A spring that plays once, or a finite number of times,
  says `At(rest)`: the first instant a frame sees it at rest, which a 60 Hz scan of the closed form finds to within one step and a
  bisection of that step pins down (`Span::rests`, kept per track until its keyframes or entry speed change). A spring still moving
  at the end of the 20 s scan has no instant to give and stays `NextFrame`.
- **`CssAnimations::dormant_wake`** is the earliest instant a dormant run starts (the end of its delay) or ends, taken from a heap
  of them (`Sleepers::boundaries`), and its next iteration only for an element whose event path listens for `animationiteration`
  (`path_listens`, which is also what gates the emission; Blink's `RequiresIterationEvents`). Which iterating elements listen is
  asked again when the tree's revision moves. A run that cannot say (a `play()` waiting for a frame, a negative rate, an element
  just built or commanded) is `NextFrame`; a held one, and a loop nobody listens to, `Never`. `Run::events` holds the two instants
  beside `quiet_until`, which still decides which runs a tick looks at. `animationstart` and `animationend` wake whether or not
  anything listens, since the `Animation` objects of `getAnimations()` listen by existing.
- **`CssTransitions::dormant_wake`** is the end of the delay and the end of each dormant running transition (`Playback::wake_at`).
- **`MotionValueStore::dormant_wake`**: a moving value with a `change` listener is `NextFrame` (Motion's `change` follows the
  animation, not the element being seen); one with only an `animation` listener is the end of its animation when that is known
  (`MotionValues::wake`: a tween's clock, a repeat's end, a spring's rest); one nobody listens to is `Never`, whoever binds
  it. A follower (`Node::Spring`) wakes at its own rest while its source is still, and is `NextFrame` while its source moves (a
  loop without a count, which has no wake of its own, included): it retargets with each frame it is sampled in.
  `advance_dormant` only finds the events of the listened values and no longer samples the bound ones: the frame that draws an
  element again does, and a spring follower catches up (`MAX_CATCH_UP_FRAMES`). It leaves `frame_moving`, `frame_values` and
  `written` as the last build left them, which the frame that builds an element after it wakes has to find. `change` still comes at
  the display rate, `animationStart` and `animationComplete` when they happen, and a `finished` promise resolves out of view.
- **A motion with no box sleeps like a dormant one** (`GpuixView::motion_sleeps`: dormant, or hidden by `display: none` or a
  `content-visibility` ancestor), and so does a value bound only to such elements (`value_sleeps`), so neither asks for a frame. CSS
  animations and transitions under `display: none` are cancelled and their state dropped.
- **A tick steps what is awake or due.** `step_motions` splits the motions that move into the ones that are drawn and the ones that
  sleep (`MotionSplit`, taken at the end of a frame and after a step), steps the first, and the second only when the earliest of
  their wakes is due; `MotionStep` returns the awake ones and that wake. `MotionValueStore::step` leaves a moving value bound only
  to sleeping elements as it is (`BindingIndex::bound_only_to`). A frame built whole does the same (above).
- **`getAnimations()` and the commands of an element that is dormant read the clock**, not the instant of the last frame: no frame
  or tick need have come for it for any time (`GpuixView::api_instant`).
- **`getFrameWorkCounters().dormantTicks`** counts the runs of `dormant_tick` (`resetBuildCounters` does not clear it).

Dormant ticks over 60 ticks of 40 culled cards, clipped by an `overflow: hidden` scroller: a motion loop 60 before, 0 after; a CSS
colour or stroke loop with no listener 60 to 0, and the page costs what an empty one costs (painted frames, patched frames,
elements built, motions synced all 0); 20 culled bound motion values with no listener 60 to 0, with a `change` listener one a tick as
before. With an `onAnimationIteration` listener, 200 ticks of 40 loops of 1 s take 200 dormant ticks before and 3 after (one per
iteration), each delivered in the tick that passes its boundary. Culled tweens, CSS animations and CSS transitions of 500 ms end in
the tick that passes 500 ms, with 32 dormant ticks before and at most 2 after. A patched tick of one visible motion loop beside 40
culled motion loops and 40 culled CSS loops syncs 41 motions before and 1 after, the work of the visible loop alone. Under
`display: none`, 60 painted frames and 4800 motions synced before, 0 after. Over 150 ticks of 20 cards, a culled or skipped native
spring takes 40 dormant ticks before and 1 after, a spring motion value with no listener 41 before and 1 after, and a follower of a
value at rest 41 before and 1 after; the completion comes in the tick it does for the same spring in view. A spring with a `change`
listener keeps a tick a frame.

## Skipped content (#97)

Skipped content (`content-visibility: hidden`, or `auto` scrolled far away; see
[observers-and-content-visibility.md](observers-and-content-visibility.md)) costs the window no frame. A page of cards that each
run a `motion.div` loop, a `motion.path` `d` loop and a CSS colour loop draws nothing over 60 ticks, whether the loops started in
skipped content or were running when it began to be skipped: 0 painted frames, 0 patched, 0 dormant ticks, 0 motions synced, the
same as 0 cards. Two things used to cost, and are fixed:

- **A whole frame rebuilt the path to every skipped host.** `running_motion` named a motion by `is_animating` alone, so a motion
  under a host that skips (no box, nothing built) was a running source: `compute_deltas` put it in `changed`, the spine of the frame
  took its host and every ancestor, and a hover frame over a sidebar rebuilt the page around eight skipped hosts instead of
  replaying it (300 elements built over 20 hovers, 120 for cards that run nothing). It now leaves out a motion whose host has no box
  (`is_hidden`: `display: none` or a skipping ancestor; an `<svg>` shape counts as its `<svg>`), so a skipped subtree has no running
  source, as `Retain::skip_content` says. A motion on the skipping host itself is not skipped content and runs as before.
- **A tick that changed nothing drawn was drawn whole.** A paint-only write to a motion value bound inside skipped content requests
  a tick (`Repaint::MotionWrite`); the preview found no unit (the element is skipped), and `build_patch` declined it as `NoUnits`,
  so gpui drew the whole frame: 20 writes, 20 painted frames. A preview with no unit now steps the clocks and calls
  `repaint_in_place` with no root, which builds, lays out and presents nothing: gpui counts it in `PatchCounters::empty_ticks`
  (`getPatchCounters().emptyTicks`), and not in `patchedFrames`. `step_clocks` emits the transition and animation events the units
  would have. A preview with no unit but with elements about to enter the dormant set (or whose verdicts moved) is still drawn
  whole, counted as `Dormancy`, since the frame is what settles that: left to an empty tick, culled transitions never became
  dormant and their `transitionend` never came. `NoUnits` is no longer a key of `unpatchable`; `Dormancy` is.

20 hovers with 8 skipped hosts of looping cards: 300 elements built before, 120 after (the number for hosts that run nothing). 20
writes of a motion value bound in 8 hidden hosts: 20 painted frames before; 0 painted, 0 patched, 0 declines and 20 `emptyTicks`
after.

**An `auto` host inside the margin but clipped away** by an `overflow: hidden` scroller is not skipped content: it is built and culled, so its loops are dormant like those of any culled card. This holds where the host began visible and was scrolled or pushed out above or below the clip. Below the clip the content mask is empty, and an empty mask culls every child tested against it (see [culling](retention.md#culling-clipped-content-38)): 0 painted, 0 patched and 0 declines over 60 ticks, the cost of an empty page.

## Hover patches

A hover that only changes how elements paint (a row that takes another background colour under the pointer) is drawn like a tick:
the roots that hold the restyled elements are built again and gpui writes the primitives they paint over the frame shown, where it
used to be a frame built whole. Three parts: the classification of a hover, the route from the pointer to a tick, and the roots a
patch can repaint ([Patch roots](#patch-roots)).

### Which hovers paint only

`events/hover_paint.rs` decides, from the styles alone, and `HoverChange::restyle` in `events/dispatcher.rs` applies it to the
elements a hover change moves: it says `None` (no element that entered or left declares a style for it), `Paint(ids)` or `Whole`.
A refinement paints only when the style it resolves to (`resolve_pointer_states`, the same fold a build makes) differs from the one
without it in nothing but:

- `backgroundColor`, and `background` when it is a colour (a gradient is not looked into);
- `color`, `outlineColor`, `textDecorationColor`, and every border colour in any spelling: the colour longhands, `borderColor`, and
  the shorthands (`border`, `borderBottom`, ...) when the width and style of every side stay what they were (the sides are parsed,
  as a collapsed table reads them); the outline shorthand likewise;
- `boxShadow` when the layers keep their offsets, blur, spread and `inset`: only the colours differ;
- `opacity`, while the element stays on the same side of 1 (a value below 1 makes an effect group, so crossing 1 changes the
  kind of what is painted).

**A colour has to keep its visibility, except a background.** A patch writes the primitives of an operation over the ones it had,
so the operations must be the same ones, and gpui paints no quad for a transparent border, no glyph for a transparent text and no
shadow for a transparent one: a hover that takes one of those from invisible to visible adds an operation, and is `Whole`. A
side of a border that draws nothing (no width or no line) has no visibility to keep.

The background is kept. A hover that gives a background to an element that had none (the mailbox row of ghia-bench:
`hover: { backgroundColor }` over no background) would add a quad to the operations of the root, and a hover back would take it
away. So an element whose `hover` or `hasHover` sets a background colour (`StyleDesc::keeps_background_quad`) is built with a fully
transparent background where it has none, and with gpui's `Style::keep_transparent_background` set, which makes gpui paint the quad
of a transparent background ([syncing-upstream.md](syncing-upstream.md#a-transparent-background-quad-that-is-kept-zed-stylers-sceners)).
The quad is in the root both ways and the hover writes a colour over it: `hover_paint::background_quad_kept`. The kept quad takes
no part in a hit test (a background never does: the hitbox of an element is its own, and `pointer-events` decides it) and paints
nothing, so the page is the page of a build without it. It does not apply to a background that is more than a colour
(`background-clip: text`, which makes the colour a layer of its own, an image, a gradient, a colour the root context does not
resolve): those compare as before. (A first version let the patch find out: the operations differed in number, gpui declined as
`Operations`, and the tick was a patch attempt and then the frame built whole, 13.0M instructions a crossing in the mailbox proxy
against 8.7M.) `active`, the group states and the focus states are not kept: they are frames built whole for another reason, and a
quad per element for them would be paid for nothing.

Everything else is compared whole, so a property this module does not list is not paint-only: layout, font, `transform`, `cursor`,
`zIndex`, a gradient, a custom property, a `transition*` property the hover sets. `whileHover` is never paint-only, and neither is a
style with `@container` rules.

**What a hover starts is what counts** (`motion::transitions_start_only_colours`, `hover_paint::transitions_stay_colours`, one predicate for
every site: `paints_only`, `vars_paint_only`, the commit's `restyle_paints_of`, and so the candidacy of `paint_hover_of`). A transition starts
only for a property whose computed value changed and which the element's list names (CSS Transitions, 3), so the question is not what the
list names but whether anything it names that the hover changes is more than a colour. The properties a hover that paints can change
and that are not colours are two, `opacity` (within one side of 1) and `box-shadow` (the colour of a shadow, or a shadow that a `var()`
gives, whose declaration differs: `changed_non_colours`); a changed colour is never a reason. So the list may be anything: Tailwind's bare
`transition` (colours and `opacity`, `box-shadow`, `transform`, `filter`...) and `all` under a hover of a background or a text colour start a
transition of that colour and nothing else (as in a browser, which fires `transitionrun` for `background-color` only), which a patch runs.
A hover is `Whole` when it changes an opacity or a shadow that a list of the element names (`all` included), since a run of an opacity or
a transform starts as a frame that re-layers and a run of a shadow paints an operation more; and a hover that changes a colour under a list
that names none of what it changes starts nothing, and is patched with no ticks after it. A list that is not known yet (a `var()` in
`transition` or `transition-property`, or a `var()` in another `transition*` property with no list written, which leaves `all`) and one that
does not parse names everything, and the element's state styles' lists count too. What the hover changes is read of the element and its
refinement alone: an element below that inherits a changed `color` starts no transition of its own for it (a parent's new colour is not a
change of an unset `color`, `css_transition.rs` `a_parents_new_colour_is_not_a_change_of_an_unset_color`, and a browser would start a run of
`color` there, which is a colour), so no element below is asked.

**A list lifts nothing; a run does.** A transition list that names an opacity, a transform or a filter (Tailwind's bare `transition`, `all`) does not make an
element one that may lift: `restyles_beyond_hover` does not ask of the list (nor of a `var()` in the duration, the timing function, the delay or the behavior, which
Tailwind's `transition` holds and which say how a run goes and not on what: `TIMING_KEYS`; one in `transition` or `transition-property` is a list not known and is still a
reason), so a row whose hover paints is a patch root with such a child in it, as nearly
every row of a Tailwind UI has (the `hover-row-transition-child` scenario of the perf gate). What lifts is a *run* of an opacity, a transform or a filter that
is current, which a commit starts (a `hover` that is declared and changes an opacity or a transform is no paint hover and refuses the root as ever). The
scan keeps whether a list in the subtree could run one (`PatchRootScan::can_run_a_lift`, `hover_paint::can_run_a_lift`, once per revision), and
`Retain::can_be_patch_root` then asks of what runs now: `Retain::lift_runs`, the elements that run (`dynamic`) whose record says the last build lifted them
(`lift_z` or `lift_run`) with no lift in their declared style (`hover_paint::may_lift`), taken when a draw's first pass begins like `quiet`, so the passes of
a draw and the one that is compared judge a root alike. A root that holds one is no patch root (`Retain::runs_a_lift_in`), for what is built in a patch root has no
unit of its own (`begin_unit`): the child would be built whole by every tick of its run, where outside one it is a unit and the ticks are patches of it (#81).
The frame in which a run starts is built whole whatever (it is no paint), and the root is judged again by the frame after it, which is how the run leaves
the patch root: the commit's frame builds the root as a patch root (the run was not known when it was entered) that is recorded as none (`Below::busy`), the
next tick is built whole too, and the child is a unit from the tick after (`hover-transition-child-patch.test.tsx`: start and first tick whole, then a patch
for each tick, 11 of the 12; the row's hover in the run is whole). When the run ends, the frame that ends it is built whole (the lift flips), and the next hover of the row
is a patch again once the frame that records the root has been built. What a commit leaves declared (an opacity below 1, a transform) lifts for good, and the root is
refused as it was. `motion::transitions_only_colours` is the question of the list alone, which only the scan's flag asks.

What it costs a row that carries the list itself: a row with `transition-all` or Tailwind's `transition` lifted nothing that mattered, but it was refused for the
elements above it, so each row was the root a hover patched. It is no longer refused, and the outermost root is the one above the rows when that holds at most 64
elements, as for a row with no list at all: a hover patches the 12 rows and the section (25 elements) where it patched a row and its swatch (`hover-transition-default` and
`hover-transition-all`: 144 elements built for the 20 crossings and 72 patched units, which were the crossings and the ticks of the runs on the rows, to 500 elements built
and 20 units, one for a patch of the section that draws the ticks of every run in it, the numbers of `hover-idiom-baseline`).

**Tailwind's `transition-colors`** (v4: `color, background-color, border-color, outline-color, text-decoration-color, fill, stroke,
--tw-gradient-from, --tw-gradient-via, --tw-gradient-to`, with `transition-duration: var(--tw-duration, var(--default-transition-duration))`
and a `var()` timing function; v3 the colours, `fill` and `stroke` with literal times) is a list of colours:

- **`fill` and `stroke` are colours.** A hover restyles a `StyleDesc` and never an SVG attribute, and a paint changes no box, so a
  hover cannot start a transition of one: it only starts a transition on a property it changes, and the attributes of a shape
  are written by a commit of the app, which is no hover. A hover that changes `color` reaches an `<svg>` with `currentColor`
  paint through the `color` of the context, and a `currentColor` computes to itself (no transition of `fill` starts, as in a
  browser): the icon follows the colour showing at each tick of the `color` run, and is repainted with it. A transition of `fill`
  that a commit starts on a shape, under a root that a hover patches, is the run of
  an `<svg>` whose shapes run a paint-only animation (a unit; an SVG attribute never `changes_layout`). `stroke-width`, `r`, `d` and the other attributes of a shape are not colours.
- **A custom property matches nothing.** Ghia transitions no custom property, registered by `@property` or not (see [deviations](deviations.md#stylesheets)), so a `--tw-gradient-from` in the list names no
  property and starts nothing; a hover that changes one is not paint-only (a custom property is not in the list of
  `differs_by_paint_only`) and is a frame built whole, which shows what a patch would (the gradient is the same at every instant;
  a browser with the `@property` registration fades the stops, Ghia swaps them).
- **A `var()` in the duration, the timing function, the delay or the behavior says how a transition runs, not on what.** Only a
  `var()` in `transition` or `transition-property` leaves the list unknown (`var_substitution::holds_key`). With no list written
  (`transition-duration: var(--d)` alone) the properties are `all`. An unknown list names every property, which only matters to a hover that
  changes an opacity or a shadow.
- **A colour that a `var()` gives is paint, when it resolves to a pair that paints** (`events/hover_vars.rs`, `hover_paint::vars_paint_only`;
  v4's own `background-color: var(--color-blue-500)` inside `:hover` and `@media (hover: hover)`). The style holds the text until the element
  is built, so two things are read. Statically (`paints_only`, memoized by style, no tree): the held declarations of the two states differ
  only in the keys of `PAINT_KEYS` (colours and what draws one), and a hover that sets a custom property is not paint-only
  (`custom_properties` is compared whole), so every other `var()` reads the same value in both. Such an element is not one that
  `restyles_beyond_hover`, which only a `var()` outside those keys is (`holds_var_declarations_beyond`), so its root is recorded; a
  `var()` that differs in `boxShadow` is a changed shadow, and in any other key a changed colour. At the hover
  (`hover_paints_only`, which has the tree): the custom properties of the element are worked out from the elements above it (a walk of
  the ancestors, none of the subtree), both states are resolved against them (`var_substitution::resolve`) and the pair passes the
  rules of a literal pair (`differs_by_paint_only`), so a text, border or shadow that resolves to transparent adds or takes away an
  operation and the hover is whole; a background keeps its quad (`keeps_background_quad` sees a held `backgroundColor`), so one that
  turns transparent is written over it. A value that does not resolve (a missing name, a text that is not a value of its property), a
  `background` that resolves to a gradient and any element on the path that declares a custom property under a state or an
  `@container` block (it may be in that state, which the tree does not say) are whole, as is a state that declares or changes a `var()` in a property that is not a colour; a `var()` that reads the same in both states is patched as it was. A state whose only held declarations are of the duration, timing function, delay or behavior of a transition (Tailwind's `transition`) is judged as held, with no resolved copy (`var_substitution::resolves_only`) when both the state without the hover and the one with it are such; a colour `var()` in either (`transition-colors hover:bg-gray-100`, a ghost button) resolves both, since a style as held is not compared with a resolved one; the build still resolves them for every element it builds that holds one (`build_element`, and `motion::resolve_vars` for the declared style), which is where `hover-transition-default` spends its `styleDescClones`. A
  commit that changes such a colour (`restyle_paints_of`) is still whole.

**The ticks of the run.** The build of a patch's unit records nothing (`Retain::suspend`), so what it found running on each element
it built is collected by `Retain::dynamic_bits(id, bits)` and handed to `Retain::land_patch` when the patch is drawn
(`continue_after_patch`): for a patch root, the transition bit (and the `Spliced` bit a rebuild re-emits with the bits of the contents) of each built
element is written into `Retain::dynamic`, or cleared where the build found none (a run that ended), as a frame built whole writes it
at its end. A unit that a patch builds (a hover inside a focused editor host or a `MotionValues` element, or a restyle that a relaid
root covers) only gains the transitions it started: its frame found what runs in it and clears a run after its end, and a patch that
cleared one would drop what the records of that frame still follow. What it gained it keeps (`Retain::patch_started`, which a patch root's started runs join too) and treats as a
patch root does from then on: a later patch that builds the element, a patch root or not, says when the run ends, which clears the bit, so a unit is not built
by ticks for a run that is over. A frame that builds the element writes `dynamic` again and the element leaves the set. An anchor or a
box root is no unit: its ticks cannot select it (`root_holding` looks among the units and the patch roots), and the frame built whole after
does not record one while a run is in it (`end_anchor` refuses `own.dynamic`, `box_root` needs no running). A patch that finds a
transition in one, on an element that had none in `dynamic` or asleep in `dormant`, is declined (`RunInRelaidRoot`) and the frame is built whole. A tick then finds the element among the dynamic ones and
builds the root that holds it: `Retain::preview` looks for the innermost unit or patch root (`root_holding`), which is a patch root
for what a hover started. A frame built whole that finds such a run does not give up the root: a patch root may hold running
transitions that only paint (`Node::runs_a_paint_transition`, `Below::busy`; not a run of an opacity or a transform) and is still
recorded as one while they run (`recording_as`), where any other motion in a root is a reason to build it again and record nothing.
In a `div` scroller too, since nothing moves a recording of a root that runs: a scroll of a `div` moves its roots' recordings without a build, and
a recording of a run is frozen at the instant it was made, so every path that moves or reuses the recordings of a `div` scroller is held while a
root in it runs, as it is for a unit ([A root in a `div` scroller that runs a colour transition](#a-root-in-a-div-scroller-that-runs-a-colour-transition)).
A patch root outside a scroller holds its run and a whole frame inside the run still records the root, so the run's ticks have a unit. The row of a
`<virtual-list>` differs in what a wheel step does: a frame that moves the rows builds the ones that hold a run again where it puts them, so the root is
patched and recorded while the run goes on and the step is a translate ([A row of a list that runs a colour transition](#a-row-of-a-list-that-runs-a-colour-transition)).

- **`hasHover`.** An ancestor whose `:has(:hover)` state changed is named when its `hasHover` refinement paints only.
- **A group is `Whole`.** An element that declares a group (`group`) restyles its followers, which may be anywhere below it, and
  a root that holds the group or a follower is not left unrecorded for a patch (see below). `groupHover` followers are
  therefore a frame built whole.
- **Several elements** (a row and the text in it) are named together; one that is not paint-only makes the whole change `Whole`.

A scroll does not ask whether a hover would paint or restyle: the hover under a still pointer is not recomputed while it goes on ([Under a wheel](#under-a-wheel-slice-g3e), [scroll.md](scroll.md#the-hover-under-a-still-pointer)), and the tick of a hover that follows a scroll is patched as any hover that paints.

### From the pointer to a tick

`dispatcher::update_hover` leaves the elements of a `Paint` change in `PointerState::paint` and says the view needs no frame
(`Output::restyle` false); `dispatch` hands them out as `Output::paint`, empty whenever anything else in the same input restyles
(`restyle` true: a press that changes `:active`, a hover that is not paint-only), since a frame built whole draws them, and keeps
them in `PointerState::paint_pending` for the tick. The four places that deliver an input (the deferred move through `submit`,
a press, a release and a file drag in `events/listeners.rs`) ask the window for a tick, `Window::request_tick`, where they used
to notify the view. A listener for the boundary events (`mouseenter`, `mouseover`, `pointerenter`, on the path of the element or on
`window`) does not make the hover `Whole`: the frame never waits for the handler (the view is notified, and the events go to JS
without blocking), so what the handler writes arrives as any commit does, as a commit patch when it only paints and a frame built whole
when it lays out (see [Commit patches](#commit-patches)).

The tick is drawn by a patch frame if the patcher takes it and by a frame built whole in the same draw if it does not (the
window is dirty and the view renders, as for any tick), so a decline for any reason still shows the hover: the frame takes the
pending elements and the pointer's chain as it takes any other source. With patching off (`setPatchEnabled(false)`,
`GPUIX_PATCH_OFF`) or the retention off the tick is always whole.

### Patch roots

A patch repaints a retained root, so the frame built whole has to leave the roots that a hover or a commit can restyle ready to be
repainted, before the pointer arrives or the commit lands. These are the *patch roots*: gpui keeps what it needs of a root's surroundings when it records it (`retained(..).patchable()`), and Ghia
keeps what builds it again.

- **Which roots.** `Retain::can_be_patch_root` says, per subtree revision, whether an element is a candidate, and the subtree holds
  at most `PATCH_ROOT_MAX_ELEMENTS` (64) elements (a row, a card or a small control, not a page of cards) and has no size an
  intrinsic keyword gives and declares or follows no group. It is a candidate when one of:
  1. it, or something below it, declares a hover that only paints (`hover_paint::paint_hover_of`: all it declares of `hover`
     and `hasHover` paints only, it has no `@container` rule), and nothing is lifted out of it (the element's own lift is not that: see
     below);
  2. it is a row of a virtual list, whatever its style (a commit restyles rows that declare no hover: the selection). What a
     relocatable row holds is built whole already (its children keep no recordings), so the flag asks nothing more of the build, and a
     row consumes what is lifted in it;
  3. nothing in it is worth a root of its own (`Retain::worth`: no element below it has a child or is costly to build, so none of
     them is recorded or skipped by a frame), it lifts nothing, and nothing runs or sleeps in the window (`Retain::quiet`). A patch root
     records nothing inside it, which for such an element changes nothing that is recorded, where a unit in it (something runs on
     it) would be taken from the frames. This is decided from the tree and not from the record of the last build of the root (which
     says the same for a root built before), since the pass that builds a frame again to compare it sees the record the first pass
     made (see below). `quiet` is the one input that moves with a frame: it is taken when the first pass of a draw begins and kept for
     the passes after it and the pass that is compared. The element itself has to be worth a root, or there is nothing to patch.
  The outermost recorded or skipped root with the flag is a *patch root* (`Record::patch_root`) if nothing is lifted out of it
  and nothing runs on it (`to_record` leaves a root with a running animation unrecorded: it is built every frame). A patch root is
  wrapped as `gpui::retained(..).patchable()` and its `FrameEnv` is kept in the plan (`Plan::patch_roots`, `Plan::patch_root_ids`),
  next to the units of running animations and apart from them: nothing runs on it, so it is not a source for a time-driven change. An
  element the build excludes from every record (a scroller, below) is a reason to refuse it. A patch root is what gpui keeps a `PatchUnit` and the
  surroundings of for every frame, so the more roots there are, the more a frame built whole costs (measured below).
- **A table row is a patch root** (`tr:hover { background-color }`, a `transition-colors` run on the row), with separate or collapsed borders: a row
  and a row group are boxes of the table's layout that gpui records like any other, and a hover is paint only, so the patch asks the table for no
  layout ([retention.md](retention.md#table-rows)). A row is never a box root, so a commit that changes the layout of a cell (the text wraps to another
  line) is not patched at the row: the rows after it move, and the frame is built whole (`table-row-retain.test.tsx`: pictures and boxes equal to retention off).
  As for any row, the first hover after the row was built is a frame built whole (`Registrations`: the recording the frames that built the page made holds
  its cells as roots of their own) and the hovers after it are patched. A collapsed table paints the borders of its parts, so what a patch of a part cannot
  repaint is whole: a hover or a commit that changes any border of a part (`hover_restyles_collapsed_borders`), and the ticks of a run of a border colour on one
  (the table is the unit of the run, `Retain::borders_run`); a background is a patch, as in a separate table (`table-collapsed-retain.test.tsx`,
  [retention.md](retention.md#tables-with-collapsed-borders)).
- **What is built inside a patch root is built whole and recorded by no root of its own** (`Retain::patch_root_unit`, as in a unit:
  nothing inside is skipped, and no node inside is recorded), so that a patch, which builds the root as one piece, lays out,
  registers and paints what the recording of the root holds (a nested root is a `retained` element that registers dispatch nodes of
  its own: 74 against 122 in the first page tried). A frame built whole that rebuilds a patch root therefore builds everything in it,
  where its nested roots would have been replayed; the cap is what bounds that. This is decided before the root is built, from
  the tree, so it has to be right for the roots that are recorded:
  - nothing **lifts out of** the root: no element in the subtree might lift (`hover_paint::may_lift`: positioned, a `z-index`, an
    opacity below 1, a transform, a filter, a mask, a clip path, `content-visibility`) into a stacking context around the root, unless the
    root is a row of a virtual list, which consumes whatever is lifted in it (`stacking::is_virtual_row`), or forms a stacking context
    itself, which takes what is lifted in it. A root that hands elements to the context around is recorded as one that does, and
    leaving the roots in it unrecorded changed how it replays (found by the retention fuzz under the verifier). **The root's own lift
    is no reason to refuse it**: gpui patches a lifted root where the context orders it (it must say the same `lift_z`, and the patch
    must hand nothing to a context outside it, `PatchDecline::Lifts`), so a TanStack Virtual row (`position: absolute; transform:
    translateY()`, a `:hover` background, an absolute box of its own, in a `position: relative` container) is a patch root, and a
    crossing of rows is a patched frame (stack app, hover phase: 8.9M a crossing, whole, to 3.2M, patched; 217M to 125M over the phase).
    `scan_patch_root` keeps per element whether it lifts itself (`PatchRootScan::lifts`, what its parent sees) and whether something lifts
    out of it (`PatchRootScan::lifts_out`, which refuses it): `lifts_out` is a lifted child (or one lifting out of the child) while the
    element forms no context. The scan reads the declared style, and the build lays out another one when an animation, a transition, Motion,
    a `var()` in a property outside `NON_LIFTING_KEYS` (one held by a state block too), an `@container` block, a block of a state other than `hover` and `hasHover` (`active`, `focus`, `focusWithin`, `focusVisible`, a group, `disabled`) **that declares a key outside `NON_LIFTING_KEYS`** (`hover_paint::state_restacks`)
    or a `hover` or `hasHover` that is more than paint (an opacity that crosses 1, a transform, a size: `hover_paint::paint_hover_of` says `No`)
    restyles the element (an animation that ends at opacity 1 forms no context, `active: { opacity: 1 }` over a lower opacity none while pressed), so both
    answers are given as the safe side: an element **forms a context** only when it does as declared and nothing but a hover that paints only restyles it
    (`hover_paint::forms_context_in_every_state`; `stacking::creates_context` over `Resolved::of_style`; as the scan does not know whether the
    element is a flex or grid item, one whose `z-index` alone forms a context is judged as forming none), and an element **lifts itself** when
    `may_lift` says so, when it forms a context as declared (a `transform-style: preserve-3d`, a Motion transform key or a mask border forms one and
    lifts at `z-index` 0 without `may_lift` naming it) or when something other than a hover that paints only might restyle it (`hover_paint::may_lift_in_any_state`).
    A `position: relative` or `absolute` root at `z-index: auto` (a Tailwind card with an `absolute` badge, a `relative` row with a `relative` dot) that declares the hover itself is taken as a context too when nothing it holds can have a `z-index` other than 0 (`PatchRootScan::pseudo_context`, `stacking::may_form_context_alone`,
    `stacking::may_leave_z_zero`, one pass of the same scan: `PatchRootScan::z_escapes` is whether something in the context of the element may sit at another
    `z-index`, and `z_escapes_as_item` what only an item of a flex or grid container can (the container counts it, so the cached scan of a subtree reads nothing
    outside it); the argument and what it refuses are in [layout.md](layout.md#stacking-contexts-and-zindex-c3)): the build flags it for gpui and for its record by
    `Retain::forms_pseudo_context`, and `can_be_patch_root` takes the root unless an element above sets `visibility` (`hides_above`) or the frame began with a run
    on a `z-index` or a `visibility` that no style of the subtree says, a script's `element.animate()` (`Retain::stacking_runs`, taken from the animation and transition stores
    when the first pass of a draw begins, as the runs that lift are). A static root
    that holds a `relative` descendant is not this (the descendant lifts out of it): that is the `hover-positioned-child-static-row` scenario, whole.
    **A state block restacks only if it can.** A design-system button declares `:focus-visible` (an outline, or Tailwind v4's `ring` as a `box-shadow` over `var()`s and
    custom properties), `:active` (a background) and `:disabled` (an opacity), and a row that paints on hover and holds one was built whole, because any block but a hover
    was counted as a restyle that might lift. A block restacks (`hover_paint::block_restacks`) only if it declares something that is not in `NON_LIFTING_KEYS`: the
    colours and what draws one (`PAINT_KEYS`), the timing of a transition (`TIMING_KEYS`) and `INERT_KEYS` (`outline-width`, `outline-style`, `outline-offset`, `cursor`,
    `pointer-events`: an outline is painted over the box out of the flow and neither of the others reaches a paint order). The block is compared with the
    same block cut down to those typed fields, so a property the check does not name counts, and so does a reset or a revert; custom properties do not (a `var()` that reads one is
    judged by its key, and a transform that reads one keeps its text in the base style, which `may_lift` reads), and a block of a state inside the block is asked the same.
    `opacity`, `transform` and its parts, `filter`, `position`, `z-index` and the rest of what `may_lift` names stay restacking (`active: { transform: scale(.95) }`, `focus: { opacity }`).
    `disabled`, `enabled`, `hasDisabled` and `hasEnabled` are read **in the state the control is in**, as the build reads them (`ControlSource::states`): `disabled: { opacity: .5 }` on an
    enabled button restacks nothing, on a disabled one it lifts as a declared opacity does (`hasDisabled` and `hasEnabled` look through the descendants, which a subtree too big to look through
    answers as restacking). That is sound because the state is a prop (`disabled`, `formControl`) and a write of one (`RetainedTree::set_custom_prop`) moves the `subtree_revision` of the element
    and of every element above it, which the cached scan of a subtree is keyed by, and is `Dirty::Layout`: a frame built whole or a relayout patch that builds the roots from the live tree, never a
    paint patch drawn from a record made for the other state (`hover-state-variants-patch.test.tsx` toggles `disabled` between hovers and under the pointer). The states that the pointer and the focus decide (`active`,
    `focus*`, a group) move no revision and are judged as any. The gate's `hover-state-variants` records it: 15 of its 20 crossings are patched, and the five built whole are the first (the section holds the row of the disabled
    button, which lifts out of it, so no root holds the rows the first crossing restyles) and the four that enter or leave that row.
    A root is refused too often, never too seldom; the build re-decides with the real flags. `Recording::patch_root` and `Record::patch_root` then ask `Node::hands_lifts_out` (`!forms_context && below.lifts`),
    the clause that a relocation does not share (`Node::blocks_move` is the one a relocation asks: the relevance watch, and a hole among what the root hands out; a
    recording that is moved takes plain boxes along): a patch prepaints the watch itself. A lifted row that forms no context and holds a lifted child, and an element above a lifted row, are not patch roots;
  - nothing in it is **excluded from every record** (`Exclusion`): a recording refuses a root that holds such an element when the root is left,
    and by then the roots inside it were already kept from being made, so an element above an in-flow `overflow: auto` div that holds hover rows was
    no root and neither were the rows (every hover there was a whole frame, `Outside`). `scan_patch_root` therefore holds per element whether it or
    something below it is one (`PatchRootScan::excludes`), from what the tree says before the build (`Exclusion::declared`, `retain/declared.rs`, the
    predicates the build decides each exclusion by: a scroller is `scroll::Axes::scrolls_for_user`, a `position` is `Exclusion::of_position`, which the build calls too),
    and `can_be_patch_root` refuses on it; the roots that
    are left are the rows, as for a positioned scroller, which lifts. Covered: `Scroller` (`overflow` `scroll` or `auto` on an axis of a host element that is not
    `display: contents`, the only one that has a scroll handle), `PaintReporter` (`onScroll` on such an element when it has a scroll offset), `Highlight`
    (a `highlight` prop), `VirtualList`, `Anchored`, `LayoutAnimation` (a `layout` prop), `DisplayContents` (a host element only: a custom element with that
    `display` is built as one), `Sticky`, `Fixed`, `UnstableLayout` (`lays_out_unstably`). Not covered, because only the instance says so after it is built: `Svg` (not yet
    rasterised, or a big document that moves) and `CustomElement` (no `retain_state`); a root that holds one is refused when it is left, as before. An
    exclusion a state block declares (`hover: { position: 'sticky' }`) is not in the declared style the scan reads either, nor is a style that motion or a
    focus variant folds before the build reads `position` or `lays_out_unstably` (a natural width a motion asks for). Nothing in a `display: none` element
    counts: the build returns at it before every exclusion, so the scan takes it, and what is below it, as holding none (as the element declares it: a
    `display` transition that keeps it built, and a `content-visibility` that skips what is in it, are no revision of the subtree the scan is cached by, and the
    build remains the backstop). The other facts of the scan (`lifts`, `unfit`) do not stop there. The test renderer checks that the build and the scan agree:
    `Retain::check_declared` compares, for every element the build finishes, the exclusions the build sites gave it (`Retain::exclude`) with `Exclusion::declared_in`
    for the style it was built in, and counts a difference in `getBuildCounters().declaredMismatches` and on stderr (`[retain]`); `perf-gate` fails if it is not 0
    (it is not one of the recorded counts), and the hover patch tests assert it. That it is 0 proves that the two predicates agree on the style the element was
    built in, not that the style the scan reads (the declared one) equals it: container folds, state overlays and the styles of an item, a contained or an
    anchored element reach the build and not the scan, and the scan is the cheaper side of whatever differs. The `layout` prop is excluded by the build before
    its return at `display: none`, which the scan does not read there: a `display: none` element with one counts for the build and not for the scan, which is
    harmless, since the build refuses the root when it is left. A build site that decides from the same fact as the scan calls the shared predicate;
    a change to a build site is a change to `declared_in`. A virtual row is a root
    whatever it holds. The scroller itself is never a root (it is excluded): the rows below it are;
  - nothing in it has a **size an intrinsic keyword gives** (`min-content`, `fit-content`, ...): its box is measured under another
    style and asked for again, and a retained root that holds one is laid out again by every frame unless the box is a root of its own
    (`retained-intrinsic.test.tsx`);
  - nothing in it declares or follows a **group**, which the verifier found a patched root of mismatching its frame built whole
    (`group-state.test.tsx` under `GPUIX_RETAIN_VERIFY=1`); the cause was not found, so a group is a frame built whole.
  A pass that only lays out builds the root the same way, and registers nothing.
- **A patch root that a late build skipped inside a patch root is none.** gpui builds a root late when it cannot replay it, and the roots in it that nothing changed are skipped by that build (`retained_root`); a frame built whole builds them inside the patch root and records none, so a patch of one would name a retained root that the frame built whole after it (the verifier's reference, or the next frame) does not make. `Retain::registers_skipped_patch_root` refuses to register such a root (the patch root above it is the one a hover is mapped to). A page of at most 64 elements is one patch root, so a hover over a box in it (an atomic inline is built, where an inline `<span>` is not) is a patch of the page or a frame built whole, as the tiny pages of `inline-has-state.test.tsx` and `tables-has-state.test.tsx` were found to need under `GPUIX_RETAIN_VERIFY=1`.
- **Where the environment comes from.** A root that is built keeps the `BuildStart` taken when it was entered, which is why the flag
  is asked at `enter` (`Entry::patch_root`); a root that is skipped (`retained_root`) has it from the skip. Off with patching
  (`Retain::set_patch_roots`).
- **The preview.** A tick takes the hover from `Sources::hover_paint`, the elements the dispatcher left in
  `PointerState::paint_pending`, and does not look at the chain's difference (it is the dispatcher's classification that says
  whether anything needs to be repainted): `compute_deltas(preview)`. Each element is mapped to the innermost unit or patch root
  that holds it in the last frame built whole, walking up the tree; an element no root of the frame holds (the frame skipped the
  root above it, so it never visited it, or the root is not a patch root) is `Unpatchable::Hover(id)` and the frame is built whole:
  that frame visits the roots, and the hover after it is patched. A card that is a pseudo context is such a root below a box that is none (the box that
  holds the cards lifts them): a frame that replays the box visits no card, so the next hover is built whole once. `hover-positioned-patch.test.tsx` counts
  it without warming the cards, and the perf gate's `hover-positioned-child` has its one painted frame there: the first crossing, after the idle frames of
  its preparation replayed the section that holds the twelve rows, so the plan held the six sections that are roots and no row. The rule is every patch
  root's below a box that is none, not the pseudo context's. A root the frame has elsewhere than it was recorded that gpui cannot paint
  in its region (a mask that differs from the one it recorded under, a culled or direct recording, a scroller in the row that the user scrolls or that has a non-zero offset) is asked of gpui before it is built
  (`Window::patch_blocker`), and counted as `Hover:Relocated`. A row a translate moved is not one, and neither is a row a frame built whole
  replayed from a recording made elsewhere (a list or a scroller scrolled since): both keep a unit, and a patch of either paints in its region
  ([Under a wheel](#under-a-wheel-slice-g3e)).
- **After a patch.** The recording gpui holds of a patched root is of the paint before, so the elements the patches repainted are kept
  (`Retain::hover_patched`) and the next frame built whole puts them on its spine, which builds the roots above them and records
  them again. A frame built whole takes `hover_paint` and the patched elements as it takes the difference of the chain.
- **A new row is ready from its first build.** Whether a root blocks the roots in it is decided from the tree and not from the record
  of its last build, so the first hover of a row that came into view is a patch like any other. (The record was tried: the
  pass that rebuilds a frame to compare it sees the record the first pass made, and has to build the roots in it as the first pass
  did.)
- **An element the tree destroyed is not left unbuilt (hover after a wheel).** A frame built whole puts the elements that changed
  since the frame before, and their ancestors, on the spine, and what the frame did not enter stays in `Retain::unbuilt`, so that a
  tick finds a change nobody built. The rows a hover patched during a wheel (`hover_patched`, one pair for each crossing, 24 or more
  by the time the window of a list moves) are in the next frame built whole, which is the frame that moves the window and destroys
  most of them. An id the tree no longer holds has no ancestor to walk and no build to enter it, yet it was kept (`is_none_or`) and
  seeded every spine after it: each tick with a hover to paint was `Outside` (`preview`, `retain.rs`) and built whole, for good,
  after the first wheel that moved the window (a list with a scrollbar: the frame built whole that sees them was the fade's). `unbuilt` keeps
  the elements the tree holds. Pinned in `retain.rs` (`a_changed_element_the_tree_destroyed_is_not_left_unbuilt`) and in
  `hover-after-wheel.test.tsx` (solid): a windowed list of the mailbox's shape, wheeled 360 down and 360 up under a still pointer,
  and two sweeps of the pointer down it; no tick is `Outside`, the second sweep is patched at each crossing, the pictures equal
  those of patching off. Measured (`AFTER_SCROLL=1 PHASE=hover A11Y=0`, two runs each): 0 of 480 ticks patched, row crossing median
  7.8M (24 elements built, 140 replayed), phase 243.7M before; 11 of 480, crossing median 4.2M and 4.8M, phase 220.8M and 199.9M after
  (a fresh window: 18 of 480, 3.45M, 125M). The scrollbar's fade was a whole frame of its own after the wheel and replayed the rows with a delta
  (`Hover:Relocated` below); a step of it is a thumb repaint now ([A step of the scrollbar's fade](#a-step-of-the-scrollbars-fade-is-a-thumb-repaint-s43b)).

**Cost of the wider roots.** Rows of a list and roots with nothing worth a root in them are patch roots (the `PatchUnit` and surroundings
gpui keeps for each) without a hover. The mailbox rows were hover roots already, so it measures as the same page, two runs each back to
back, before and after (release addon, `A11Y=0`): `PHASE=scroll` mean 7.510M and 7.495M, median 6.82M and 6.82M before; mean 7.491M and
7.477M, median 6.81M and 6.81M after; `PHASE=hover` crossing median 4.05M and 4.05M before, 4.04M and 4.03M after (18 of 18 patched);
the Navigate proxy `APP=App` mean 41.1M and 41.1M before, 41.3M and 41.3M after (median 38.6M and 38.6M, then 40.5M and 40.6M: the
distribution is bimodal and the median moves by one key, per key the same within noise); `APP=App-detailstatic` median 16.0M and 16.0M,
then 15.9M and 16.0M. The widening does not help the mailbox: a key that scrolls the list is still a frame built whole.

**Measured** (the mailbox proxy of ghia-bench on the test renderer, release addon, `PHASE=hover A11Y=0 bun run profile-mailbox`,
instructions per row crossing, 18 crossings of 480 ticks, two runs each back to back; patching off is `GPUIX_PATCH_OFF=1`, which is
the frame built whole every hover used to be, and the tick it asks for builds nothing):

| | patching off | patching on |
|---|---|---|
| the bench app as it is (the row has no background, a hover gives it one) | mean 9.35M and 9.33M, median 8.67M | before the kept background quad: the same, a frame built whole (`Whole`): mean 9.32M and 9.38M, median 8.66M. With it: mean 4.48M and 4.51M, median 4.05M and 4.04M; 18 of 18 crossings patched, 1 scene rebuild |
| a row with a background of its own (`ROW_BG=1`) | mean 9.61M and 9.71M, median 8.90M and 8.94M | mean 4.70M and 4.70M, median 4.07M and 4.09M; 18 of 18 crossings patched, 2 units each, 0.06 scene rebuilds a crossing |

With a background of its own the hover costs 51% less (mean), and the bench app as it is costs about the same since the kept quad (a
build on the same machine, the row crossings before and after: mean 8.57M and 8.61M, median 7.84M, none patched, to mean 4.48M and 4.51M,
median 4.05M and 4.04M, all 18 patched: 48% less). What is
left of a patched crossing is the rows built (18 elements, 2.9M), the input dispatch and the fixed cost of a patch; a patched row
still builds its 9 elements, where a row whose children kept their recordings would build one (not done: see the limits). The scroll
phase (`PHASE=scroll A11Y=0`), where the row under the pointer changes while the rows are translated, was what it was for a row with
a background of its own: mean 9.03M and 9.03M with patching on, 9.02M and 9.01M off. The kept quad is one primitive more in every
row that declares such a hover: the scroll phase of the bench app as it is went from mean 7.64M and 7.63M to 7.89M and 7.88M (+3.2%,
median 6.87M to 7.14M; 14 more replayed primitives and 18 more bounds inserts a tick), the price of the quad.

Two things found by measuring: the patch compared every operation of the two rows by their debug form (formatting two floats-heavy
structs, a hundred thousand instructions each), 25.7M of a 27.9M tick (`PaintOperation::differs_from` compares the fields of
glyphs, quads and markers first now); and half of the patches made the scene again, because the recording of a row put elsewhere
marks `Replaced` with `derived: true`, which a build at the row's own place does not, and a patch tried to write the marker.

**Limits.**

- A hover that adds or takes away a primitive (a shadow, a border colour from transparent, a text colour from transparent, a
  background that is more than a colour) is a frame built whole; so is a group, a root that something lifts out of, a size by an intrinsic keyword, a root of more than 64 elements, and a
  row put elsewhere than it was recorded that gpui cannot paint in its region (`Hover:Relocated`: a mask around it that differs from the one it
  recorded under, a culled or direct recording, a scroller in the row that the user scrolls or that has a non-zero offset; an `overflow: hidden` text is a scroller that only code scrolls, and at its offset of zero it is patched; a row a translate moved and a row a whole frame replayed with a delta are patched in their region).
- A page of at most 64 elements is one root: a patch builds all of it, as a frame built whole does.
- A patch root that a frame built whole rebuilds builds everything in it.
- The children of a relocatable row cannot keep their own recordings (`Retained::prepaint_in_scope`), so a rebuilt row builds all its
  elements. Letting them replay inside the row's recording when the row is rebuilt needs nested relocation semantics (a root nested in
  a relocatable one recorded in the region of the first, replayed into a scratch frame by a patch, with hitbox ids and registrations
  that the patch hands out in order): not done, and an open design question.

## Commit patches

A commit from JS that only changes how elements paint (the mailbox row of ghia-bench: `rowStyle` to `selectedRowStyle` when the
selection moves) is drawn like a hover: the roots that hold the restyled elements are built again and gpui writes the primitives
they paint over the frame shown, where it used to be a frame built whole and, for a read of the scroll metrics after it, a layout pass.

- **Classification, in the tree** (`RetainedTree::settle_style_change`). A style change that only paints
  (`StyleDesc::differs_only_in_paint`) is also *strict* when a hover of the same change would be a patch:
  `hover_paint::restyle_paints_of` compares the style the element resolves to before and after with `differs_by_paint_only`, with no
  state and with each state either style declares, and wants `keeps_background_quad` the same before and after, no transition that
  the change starts on more than a colour (what the lists name that the change does not touch is no reason), no group and no `@container` rule. A state style (`hover`, `hasHover`,
  `focusVisible`, ...) that both styles declare and that differs in paint alone is a paint change for `differs_only_in_paint` too (it
  compared the state styles whole, so `rowStyle` to `selectedRowStyle`, which changes `backgroundColor` and `hover.backgroundColor`, was
  `Dirty::Layout`); one that only one style declares is still layout. A strict restyle takes the revision as any, and is noted in
  `RetainedTree::pending_restyles`; any other mutation (any mark that is not paint, the universal style, a paint restyle that is not strict)
  moves `RetainedTree::patch_barrier` to its revision. The classification is on while the view patches ticks and the retention plans
  (`GpuixView::sync_commit_patching`; the tree is what `applyBatch` has, and the view may be leased by the input that made the batch).
- **Routing.** A batch whose restyles are all strict is `Dirty::PaintPatchable` (`Clean < PaintPatchable < Paint < Layout`, so one
  batch or several flushes in between that are not all strict are `Paint` or `Layout` as before). `invalidate_after_mutation`, which
  `applyBatch` (live and test renderer) and the sync-dispatch route (`events/sync_dispatch.rs`) go through, asks the window for a tick
  (`Window::request_tick`) for it, where it called `notify_paint_only` for `Paint`. A request for a tick leaves the layout current as
  `notify_paint_only` does, so a read of `scrollTop` or `clientHeight` after the commit runs no pass; a tick that cannot be patched is
  drawn whole in the same draw. The elements wait in the tree (a tick peeks them) and a frame built whole takes them
  (`Retain::begin_frame`), as a patch does after it (`continue_after_patch`), as the pointer keeps `paint_pending` for hover.
- **The preview.** `Retain::preview` no longer says `Edited` because the root's revision moved: it says it when the patch barrier is
  newer than the revision the frame shown was built at. Each pending element is mapped as a hover's is (the innermost unit or patch root
  of that frame, walking up); an element no root holds is `Unpatchable::Commit(id)` and the frame is built whole, which visits the
  roots; a patch root that gpui has since put elsewhere (a list scrolled) declines through `Window::patch_blocker` as `Commit:<blocker>`.
  The patcher builds the roots with `build_unit` from the live tree, as for a hover. What an earlier patch repainted needs no note: its
  revision is newer than what the root recorded, so the next frame built whole builds it again (the verifier agrees).
- **The scroll classifier** still compares the root's revision with the frame shown, so a list scrolled after commit patches is
  built whole once (`Edited`).

The roots are the units and the patch roots of the last frame built whole, which include a row of a virtual list that declares no hover
and a root with nothing worth a root in it ([patch roots](#patch-roots)). An element that no such root holds (the header outside the list;
the outer element of a root that has a root of its own in it) is `Commit`.

**Measured** (the Navigate proxy of ghia-bench, `examples/solid/mailbox-navigate`, release addon, `A11Y=0`, 30 keys, instructions per
key over keys 2 to 30, two runs each). The selection-only variant (`APP=App-detailstatic VERIFY=0`): median 16.0M and 16.0M against
18.8M before, and no forced layout pass on any key (it was one a key, 3.6M). A key is a patched frame while the selection stays in the
view (7 of the 30: 6.7M to 13M); once the key scrolls the list (`reveal`) the scroll queues the view, which is a frame built whole
(`PendingView`), so the rows still cost their build there. The bench app as it is (`APP=App`, the detail remounts, which lays out):
median 40.7M and 38.5M against 38.5M to 39.8M, as before. The hover crossings of `mailbox-scroll-hover` are what they were: median
4.04M and 4.06M, 18 of 18 patched.

**Limits.**

- A commit that adds or takes away an operation (a background where the element keeps no quad, a colour from or to transparent, a
  shadow, an opacity across 1), changes a box, or restyles an element that is in no root is a frame built whole.
- A commit patch builds every element of the root it repaints (a row: 9 in the bench) and draws what the roots paint; the frame is not
  cheaper than a hover's.

## Contained-layout patches

A commit whose changes (a text that rewraps, a child added or removed, a style that moves boxes) all lie inside a scroller is drawn
as a patch of that scroller: it is built again and laid out, gpui accepts the patch when nothing outside it moved, and no frame is
built whole. Without it every commit that lays out costs the fixed frame (12M instructions in the Navigate proxy) whatever it
changes. This needs the contained relayout patch of gpui, which is opt-in per window
([syncing-upstream.md](syncing-upstream.md#contained-relayout-patch-zed-4359857078-afccad7649-f9a51894e7-06fc9e85e3-b133d12651-52f5a22f76-c4590da472-third_partytaffy-taffyrs-windowpatchrs-windowpatch_splicers-elementsretainedrs)):
the patcher turns it on with `Window::set_contained_patches`.

- **Anchors.** A scroller (`overflow` `auto` or `scroll` on an axis, with a scroll handle) is wrapped by the frame built whole as
  `gpui::retained(id, key of this frame, built).patchable_relayout()` and kept in the plan with its `FrameEnv`
  (`Plan::anchors`, `Retain::begin_anchor`, `end_anchor`, `anchor_root`): recorded by every frame built whole as a source for a
  patch, and replayed by none (its key is not the one of the frame before, as a unit's is not). The scroller stays an element
  every frame builds (`Exclusion::Scroller`) and what is in it keeps its roots, so a scroll still moves them. It is an anchor
  when nothing else is excluded in it (no nested scroller, virtual list, custom element, `layout` animation, highlight, ...),
  nothing runs in it, nothing in it is lifted out or placed against a block outside it, it is not itself absolute or lifted,
  and it holds at most `ANCHOR_MAX_ELEMENTS` (1024). An anchor is tried before a patch root for a scroller: a scroller is never
  recorded as a root. The window's root `<html>` is never an anchor, a patch root or a box root while it scrolls the document ([the viewport scroller](scroll.md#the-viewport-scroller)): a patch of an anchor builds and paints all of it, which for the root is the whole page, and a root that is excluded as a scroller is recorded by nothing while it keeps the elements below it from being entered as roots (a hover that only paints was `Unpatchable::Hover` on a page whose elements were all fit to be roots). The box roots and patch roots in it are what a small page's edit is held by (a layout commit on a 17-element page built all 22 elements and declined its patch, against 5 elements, `viewport-scroll.test.ts`).
- **Box roots.** A layout edit in a box whose border box what is in it cannot change is patched at that *box root*, whether a scroller
  anchor holds it or none does: a plain `div` whose own border box what is in it cannot change (`layout/box_root.rs`: a definite height,
  a length or `min-height` equal to `max-height`; a width that is a length, or auto and stretched across a block or a column flex
  parent, with `align-self` stretching and no auto inline margin; not positioned or lifted, no intrinsic size keyword, group,
  `@container` rule or `aspect-ratio`; a flex, grid or block box). It is a root like any other, recorded by the frame built whole,
  replayed by the frames that find it unchanged and wrapped as `retained(..).patchable_relayout()`, with its `FrameEnv` in
  `Plan::box_roots` (`Retain::begin_box_root`, `add_box_root`); no scroller is involved, so what is in it keeps the roots it has,
  as in an anchor. The element is one when the build before judged it recordable (`Record::eligible`: nothing excluded in it, not
  lifted, at most `UNIT_MAX_ELEMENTS`) and it is built in a plain context outside a unit, a patch root, a row of a virtual list (gpui
  lays a row out as a root of its own and declines it) and another box root: the outermost box that qualifies holds the edit. A
  root that was recorded before it qualified (the first frame has no record to judge by, and a root a frame skips keeps the record it
  was made with) becomes one when a frame built whole builds it again, which an edit in it makes, so the first layout edit of a box
  root is a frame built whole. A unit or a patch root that meets the rule is the same root with `patchable_relayout()` (`Plan::box_ids`
  names every box root, whichever list holds it) and counts as a root a hover or a running animation repaints too: only a root that
  holds a changed element is laid out again (`Retain::is_relaid`). The innermost relayout root wins: a scroller that is an anchor
  keeps the box roots in it (`Retain::relayout_holding`), so a text edit in a fixed-height row of a 100-row scroller builds the row (5 elements,
  1.7M instructions) and not the 501 of the anchor (32M, more than the 5M of a frame built whole). The anchor holds what no box root does: a
  child added to or removed from the scroller, an edit of a child that is no box root. The two coexist as follows.
  - A patch of a box root in an anchor splices what it paints, and gpui forgets the recordings made around the root, the anchor's: the next
    patch of the anchor would be declined `StaleRecording` after it was built, so `Retain::anchor_repainted` notes the anchors above the root
    (`Plan::enclosing_forgotten`) and the preview declines them `Anchor:StaleRecording` before anything is built; the frame built whole in the
    same draw records the anchor again. The box roots beside the patched one are untouched, so edits of other rows go on being patches.
  - A patch of the anchor builds and paints all of it flat, so the box roots in it are of the layout before: their records are dropped
    (`anchor_repainted`) and none is patched (`Unpatchable::AnchorStale`, `Retain::nested_in_repainted`) until a frame built whole has built and
    recorded them.
  - An anchor patch leaves no record, so a row edit that the anchor would hold, while the row is a box that a frame could make a root and is none
    yet, is drawn whole instead (`Retain::box_candidates`, `is_anchor_beside_candidate`, counted `Structure`): the frame builds that row alone,
    makes it a root, and the edits after it are patches. Without it every edit would be an anchor patch, which never leaves a record to judge a box
    by (a1-a4 at 100 rows stayed at 32M). A box that no frame records (one element, not worth a root) is no candidate.
  So after an anchor patch (a row appended) the first edit of a row is `AnchorStale` and the next a candidate `Structure`: two frames built
  whole before that row is patched again. Tests: `retain.rs` (`an_edit_in_a_box_root_in_an_anchor_...`, `a_box_root_patch_in_an_anchor_...`,
  `an_anchor_patch_makes_the_box_roots_...`, `an_edit_in_a_box_that_is_a_candidate_...`), `box-root-patch.test.tsx` (the 100-row cases).
  gpui verifies the box (`NotContained` when it changed): the decline
  is a frame built whole in the same draw, as the anchors' is. `GPUIX_BOX_ROOTS_OFF=1` makes none.
  A box that something runs in that only paints (a focused input's caret) is built by every frame and so is never recorded or
  replayed: it is wrapped keyed by the frame, as a unit is (`Retain::unrecorded_box_root`, `box_root_unrecorded`), and a patch builds
  the caret's unit flat with the rest. A box that is a row of a scroller is recorded to be put elsewhere (`relocatable`), and a patch that
  lays it out again paints it in its region as a frame built whole records it (in its region, and what it painted is put `delta` away, where the frame has the root: one a scroll or a frame built whole moved is painted so, and the splice puts it `delta` away) and rewrites its
  recording from the patch, relocation included (zed `PatchSource::relocated_rewritable`, `Window::relocated_rewrite`), so every edit of a
  row is a patch, not one in three, in a scroller that was scrolled too.
  A box root whose recording gpui rewrote keeps its own record when the patch is over (`Retain::anchor_repainted`), as the record is
  what qualifies a box: the frame built whole after the patch makes it a box root again. When gpui did not rewrite it (the reasons
  the recording cannot be put elsewhere changed) the record goes with the recording, and the box is a root again
  only on the build after the next frame built whole. The first layout edit of a box root that no frame built whole has made one is a frame
  built whole too; the edits after it are patches, also after a frame built whole that an edit outside every root made.
  **Scroll anchoring.** A scroller that was scrolled (`overflow-anchor: auto`, the default) moves its offset after a layout by what moved the
  box it anchors to, in its own prepaint ([scroll.md](scroll.md#scroll-anchoring-82)), which a patch of a root inside it never runs. gpui's
  relayout patch therefore makes the scrollers above the root pick their anchor before the patch's layout (`TaffyLayoutEngine::pick_anchors_of`,
  from the boxes of the layout before it, as a frame's pick is) and asks after it what the step would do (`ScrollAnchoring::would_act`): one
  that would scroll the scroller or drop its anchor is declined `NotContained` and the frame built whole in the same draw does it. That is an edit
  that moves a box the scroller anchors to inside the root (a taller box above the anchor in a fixed-height row at the top of the view) or restyles
  it; an edit that moves nothing the scroller anchors to (the anchor is another row, the row itself, or the root is out of view) is a patch. A decline
  has set the styles, so the frame after it finds no restyle where a frame built whole from the page before drops the anchor: the flags of the pass
  are held across the patch's end of pass and released when the patch is kept (`hold_anchor_restyles`, `release_anchor_restyles`). Tests:
  `splice_patch_tests.rs` (5 edits at 5 offsets, offset and frame equal to a page built whole), `box-root-patch.test.tsx` (the anchored case).
  **Measured** (`examples/solid/layout-scale/profile.tsx`, release addon, instructions per op; a1 is a text edit in the header
  that holds a focused input, a2 a text edit in a row of the scroller): a1 at 1000, 3000 and 10000 rows 26.2M, 73.3M and 241.0M
  before, 2.23M, 3.68M and 9.13M after (a patch of the header, `relayoutPatches` 1, nothing declined); a2 35.4M, 99.8M and 328M
  before the rows' recordings were rewritten, 9.84M, 26.3M and 83.9M after (a patch every op, `relayoutPatches` 1, `unpatchable` and `declines`
  empty; what was left at 10000 was taffy's flexbox pass over the scroller's children, which a row that answers its parent as it did no longer starts: 2.23M, 3.01M and 6.27M, [layout](layout.md#relayout-boundaries)); a hover (d) 1.53M, 1.94M and 3.37M (as before). The scroller scrolled to its middle and
  moved one wheel tick, a row edited (a3): 3.28M, 3.24M and 6.54M; a row edited after a wheel tick that moved a recording a patch had rewritten (a4,
  alternating up and down): 2.37M, 4.26M and 9.13M, a patch every op at each count (before: a frame built whole, 28M, 100M and 245M, `Box:Relocated`).
  At 230 rows (a scroller of 1151 elements, the size of `box-root-patch.test.tsx`) a4 is a patch every op as well. The tick after a patch
  moves the row, and the frame it builds finds the row's record (the one the patch kept) of the build before the edit, so it builds the row
  while its scroller moves it. A box root that a scroller moved is recorded all the same, when `skippable` would take its record
  (`Retain::to_record`: `relocates`): the row is a recorded box root of the frame shown, not an unrecorded plain element, and the next edit
  is a patch, not a `Structure` frame built whole (it used to be every second one, at 230 and at 1000 rows).

- **Which commits.** The tree notes the elements a commit changed (`RetainedTree::pending_structure`: props, style, text and children
  other than a strict restyle by paint; a created element is covered by the element it is put under, a destroyed one by the
  parent it left; a `white-space` change is one of the element, which the root that holds it builds with everything below it). A
  change of an element that is not under the window's root is no change of a frame and is noted for nothing (`outside_the_frame`): a
  subtree `detach_child` took out has its stylesheet matches taken away at the end of the batch (it is out of the document), and that
  restyle must not be a `Structure` that no anchor holds, which the next read of layout would decline. Putting it back is a change
  of its own, noted for the parent that takes it. A change noted while the element was still in the document and then taken out
  (a `setStyle` or a class toggle, then `detachChild`, in one batch, or a subtree kept out for a later frame) stays in the lists, which
  `detach_child` does not prune (a bulk clear would be quadratic in them); what plans a patch skips it, as it skips a destroyed
  element (`pending_structure_in_frame` and `pending_restyles_in_frame`, which `Retain::preview` and `is_relaid` read): the removal is
  the parent's note, and an element out of the document has nothing in the frame to patch. They answer whether an element is under
  the root by walking up once for a whole list, stopping at an element already answered. The tree moves `patch_barrier` only for a change no element is named for (`setRoot`, the universal style, `autoFocus`, `testId`). A change
  that a patch cannot follow takes one revision for the element, its ancestors and its subtree, so the barrier never stands past the
  root's revision and a frame built whole after it is current with it. While the frame shown has anchors or box roots (`RetainedTree::set_anchors`, published
  by `Retain::publish_anchors` when the frame is over) a batch whose changes are all attributed is `Dirty::LayoutPatchable`:
  `invalidate_after_mutation` asks for a tick (`Window::request_tick`) and notes the view in `LAYOUT_PENDING`, where a batch with
  an unattributed change notifies as before.
- **The preview.** `Retain::preview` maps each pending changed element, still in the tree, to the innermost anchor or box root of the
  frame shown that holds it (walking up); one that no such root holds is `Unpatchable::Structure` and the frame is built whole in the
  same draw, which makes the roots the next commit is patched in. A restyle by paint, a hover or a running animation that lies in a
  relaid anchor needs no root of its own: the anchor builds everything in it, so it is dropped from the units. Anchors come
  after the units in the list handed to the patcher.
- **The patch.** `GpuixView::build_patch` builds each anchor with `build_unit` (retention suspended: everything in the anchor is
  built flat, nothing entered, recorded or skipped) and gpui lays it out again from the window's root. The tape captures what its
  prepaint and paint would write into the registries, and when gpui accepts the patch `TapeStore::replace_recorded` puts
  those in the place of what the frame wrote for the anchor: the boxes (`getBoundingClientRect`) are published and those of elements
  the anchor no longer paints forgotten, and the selection text, start regions, painted-text log and inline paragraphs take the
  place, in the registry's order, of the writes of the tape before (`Layered::replace`). The observers are swept after the patch
  as after a scroll translate. `Retain::anchor_repainted` drops the records of everything in the anchor (but a box root's own
  record when gpui rewrote its recording), so the next frame built whole builds and records all of it: gpui's splice forgets the recordings of the roots nested in the anchor and around it, which
  are of the layout before, so none of them is skipped (`Plan::repainted`), and a unit or patch root in a patched anchor that a
  commit does not relay is `Anchor:StaleRecording` until a frame is built whole.
- **What the splice and the rewrite changed.** The anchor is built flat, so the patch registers other counts than the recording: gpui
  splices the ranges of the anchor into the frame (`PatchDecline::Splice` when it cannot) instead of declining `Operations`,
  `Hitboxes` and `Registrations`. An anchor that holds roots (text, boxes with children) and a keyed swap of the content with
  another number of elements are patched. A bar of a `div` scroller in the anchor (its thumb is noted for the scroll patch) goes with the splice: the
  thumbs the patch's own paint noted take the place of every thumb the frame kept for that scroller (whatever it painted, so a bar that was off leaves
  nothing behind), where the first of them was, and the splice declines (`PatchDecline::Splice`) only for a bar the patch did not paint, a list's (in the
  part or in the scratch frame), or a thumb of one of those scrollers that the scratch frame painted outside the part. gpui then rewrites the recording of the anchor from the patch
  (`rewrittenRecordings`), which is what lets the next commit patch it again. A root that published (every host element of Ghia
  reports its box through a layout probe) keeps its rewritten recording when it has an `on_replay` hook, as a frame built
  whole accepts for the recording (zed `c4590da472`), so consecutive commits in an anchor are all patches. Ghia reads the outcome after
  each patch (the counter moved by the number of anchors patched) and keeps an anchor whose recording was dropped as `Plan::unrecorded`:
  the next commit that changes it is `Anchor:StaleRecording`, decided before anything is built, and the frame built whole after it
  records the anchor again.
- **Focus.** A commit that adds, removes or changes a focusable element in an anchor runs `sync_focus_handles` first (the step
  of a frame built whole that gives elements their handles, drops those of the ones that went and moves nothing else that the
  frame would not), so the anchor is built with the handles the tree needs: a click, Tab and `focus()` reach the new content
  of a patch frame. `Anchor:Focus` is no longer declined.
- **Declines.** gpui declines `NotContained` when something outside the anchor moved or the anchor's own box changed (a detail
  that is as wide as its content, with a sibling that shrinks), `StaleRecording` when it has no recording of the anchor (only
  when Ghia could not tell: Ghia declines first), and `LayoutMismatch` while an accessibility tree is built. Ghia declines before
  building: `Structure`, `Anchor:StaleRecording`, and `Anchor:<blocker>` or `Box:<blocker>` for what `Window::patch_blocker` says of a root that is laid out again. A declined patch is
  drawn whole in the same draw, with the layout work of the patch kept.
- **Reads.** A batch that moved boxes (`LayoutPatchable`) leaves the layout older than the tree while its tick is waiting. A read of
  boxes or scroll metrics before the draw (`settle_pending_layout`, called by every read that lays out) prepares the patch instead of
  running a pass from the window's root: `GpuixView::prepare_for_read` runs the preview the patcher would run, builds those units as the
  patcher does and hands them to `Window::prepare_patch`, which lays the anchors out onto their nodes, computes the layout from the root,
  checks nothing outside moved and prepaints them. The prepaint publications run at once, so the read answers from the registries with
  the post-commit boxes and scroll metrics of what is in the anchor and the current ones of what is outside it, and the draw does not
  lay out or build the anchors again (see [forced reads](forced-reads.md#a-read-while-a-contained-commit-is-pending)). The patcher finishes
  the prepared patch (`Window::finish_prepared_patch`, with the tape acceptance of any patch) when `prepared_patch_units` is what the
  preview names then; otherwise it builds as for any tick, and gpui drops the prepared patch. The view's pending layout is `Waiting`
  (nothing prepared), `Prepared` or `Notified` (the view was invalidated, so the next read lays out from the root and the tick is
  drawn whole). A framework that destroys what a handler's batch detached in a batch of its own after the handler returns (Solid's
  `finishRemovals`) discards nothing: destroying an element that `detach_child` took out of the tree is `Dirty::Clean` when patch frames are
  made (`RetainedTree::destroy_element`), since the batch that detached it already said the frame changed. Anything else that changes the tree or a scroller after the prepare (`invalidate_after_mutation`, a scroll write) discards the
  patch with `Window::discard_prepared_patch`, which leaves the layout it computed in the engine and loses the recording of the anchor,
  so the frame after a discard is built whole (`StaleRecording`) and records it again. A decline of the prepare (gpui's, `NotContained`
  for one) falls back to what a read did before: the view is notified, a pass runs, and the tick is drawn whole (`PendingView`); a
  preview that declines is counted in `unpatchable` as `Read:<kind>`.
- **Counters.** `getPatchCounters().relayoutPatches` (anchors and box roots repainted after a layout), `rewrittenRecordings` (of those, the ones
  whose recording gpui made again), the `declines` above of gpui, and in `unpatchable`: `Structure`, `Anchor:StaleRecording`,
  `Anchor:Relocated` and the like.

**Measured** (the mailbox proxies of ghia-bench, release addon, `A11Y=0`, two runs each back to back). The Navigate proxy `APP=App`: median
38.8M and 38.6M a key (excluding the first), as before; no key is patched: the bench Detail holds roots (texts, a box with children) and
its handler reads `scrollTop` after the commit, so every key is `PendingView` (30 of 30) and drawn whole as it was. `APP=App-detailstatic`:
16.1M and 16.1M (as before, 7 keys patched as commit patches). `PHASE=hover` row crossings: median 4.060M and 4.054M (4.04M before), and
`PHASE=scroll` median 6.889M and 6.893M, mean 7.543M and 7.568M (6.81M and 7.49M before: the retained root the detail's anchor is, in each
frame built whole).

**Measured, G1.5** (zed `b133d12651`: the splice and the rewrite; same proxies, two runs each). `APP=App`: median 40.5M and 38.7M a key
(excluding the first; the machine was busier than at G1), every key `PendingView` (30 of 30, from `reveal()`'s read of the scroll metrics), none
patched. `APP=App-noreveal` (no read): median 28.8M and 28.7M against 28.9M and 28.5M with `GPUIX_ANCHORS_OFF=1`, so the patch alone gains nothing
yet: 4 keys are relayout patches (keys 2, 4, 6, 8, as many as `Anchor:StaleRecording` keys, 4, the frame built whole that records the anchor
again, and no patched key costs less than the whole frame next to it but one: 29.3M against 35.4M), 21 are `Commit` (the row the
selection left or came to is held by no patch root) and one `PendingView`. `PHASE=hover` row crossings: median 4.095M and 4.069M, 18 of 18 patched
(4.06M at G1), `PHASE=scroll` median 6.893M and 6.896M, mean 7.569M and 7.539M (6.889M and 7.543M at G1).

**Measured, G2** (zed `c4590da472`: a read prepares the patch; same proxies, `A11Y=0`, two runs each, instructions per key). Keys 1 to 8 of the
Navigate proxy do not scroll the list (the selection stays in view), keys 9 to 30 do (`reveal` calls `list.scrollTo`). `APP=App`: median 38.5M and 39.2M
over keys 2 to 30 (38.6M to 40.5M at G1.5; 39.0M with `GPUIX_ANCHORS_OFF=1`), in two kinds of key. Keys 2 to 8: all seven are a relayout patch,
prepared at the read and finished by the draw, no layout pass, no whole frame: median 34.3M and 33.1M (40.1M with anchors off), and keys 4 to 8, which
are warm, 31.5M and 30.9M against 38.0M. The phases of those keys, medians: the read that prepares (`getScrollMetrics`) 17.3M against the pass of 19.3M, the
draw 9.4M against 14.2M, 32.1M in all against 39.6M. Keys 9 to 30: none is patched (22 of 22 `PendingView`; 21 of them are declined `Commit` at the read, a restyle of
a row that no patch root holds (the row the selection comes to is not in the frame shown), so the read lays out as before; the one that gets as far as a prepare, key 9,
is discarded by the scroll and costs 40.5M to 47.6M against 31.5M with anchors off, the price of a prepare that nothing finishes): median 41.1M and 40.6M
(38.3M with anchors off, keys 10 to 30 within 1M of each other key by key). `APP=App-noreveal`: median 28.7M and 28.6M (28.6M with anchors off); keys 2 to 8 are the seven
patches (30.7M and 33.7M, 32.4M with anchors off), the rest `Commit`. `PHASE=hover` row crossings: median 4.118M and 4.113M, 18 of 18 patched (4.07M at G1.5);
`PHASE=scroll` median 6.882M and 6.874M, mean 7.541M and 7.544M (6.89M and 7.54M). What is left of the patched key is what the estimate of the design
kept (the detail built, laid out and painted once, the rows) and it costs more than estimated: the prepare is 17.3M, of which the detail's text shaping and
layout is the most.

**Limits.**

- A scroll write after a read that prepared the patch (the bench's `reveal()` scrolls the list on the keys that move the selection out of
  view) notifies the view: the prepared patch is discarded and the frame is built whole (slice G3 is the list scroll that composes with it).
- A mutation after the read (a second commit before the draw) discards the prepared patch, and the frame that follows is built whole
  (`StaleRecording`): gpui's discard does not keep the recording the patch started from, where a second `prepare_patch` would take it over.
- Inside the dispatch of an input gpui draws no patch (`dispatch_depth`): the test window draws at the end of a key's dispatch, so a
  key handler's tick is drawn whole there, from the layout the prepare left; the live window draws it after the dispatch.
- A scroller is wrapped as a retained root that gpui records in every frame built whole: one root more built and painted per anchor
  (`getRetainedCounters().builds`, `getBuildCounters().painted`).
- With an accessibility tree built nothing is patched.

## Scroll-only frames (in progress)

Every wheel event over a `<virtual-list>` used to draw a whole frame (`ListState::scroll` sets the offset, runs the scroll handler and notifies
the view), about 12M instructions a tick in the mailbox proxy of ghia-bench, though the only thing that changed is where the rows are.
A frame like the patch of a tick, that moves the rows of the frame shown by the scroll and builds nothing, has three steps. **Slice 1**
is the bookkeeping and a classifier that says, before the frame is built, whether it would be a translate of the rows. **Slice 2a**
draws the frames the classifier calls a translate as one: the operations and hitboxes of the rows are put where their
recordings put them at the new position, what the rows wrote into the registries is moved, the scene is made again from its log, and
nothing is built ([The translate](#the-translate)). **Slice 2b (this)** moves the thumb of the list's overlay scrollbar in the same
frame ([The thumb](#the-thumb)), where 2a declined every frame of a list with a scrollbar as `Thumb`. **Slice 3** brings in the row at the
edge and repaints the hover inside the patch: both are not built, and the frames they would draw are drawn whole.

**Runs** (zed `window/scroll_patch.rs`). Each frame records, for every relocatable retained root painted inside a list (the rows,
`retained(..).relocatable(overscan)`, see [retention.md](retention.md#rows-of-a-virtual-list)) and not inside the recording of another
(a root nested in a row that was built keeps no recording of its own: the recording around it is what a scroll moves, and a run for it
would be a root that cannot be moved), a `ScrollRun`: its row, the range of
hitboxes and of scene operations it left in the frame (a row's operations are recorded even when the clip hides them, so the count does
not change while it slides under the clip), how far from its recording it was put (`Recorded::delta`), the content mask around it, whether
an exact clip cut it, and whether it was put from its recording or built. The hooks are in `Retained::prepaint` and `paint` (a root with
an overscan, inside a list), the list notes itself (`begin_list`, the row it is prepainting, `end_list`) and a list that prepaints again
after a rolled-back first try drops the runs of the first. A list leaves a `ListFrame`: the rows it built, how far it was scrolled (the
position `ListState::scrolled` reads, in the same terms each time), its viewport and padding. They live in the `Frame`, so a pass that
is thrown away and a frame that is cleared take them along. Off (`Window::set_scroll_patch(false)`, `GPUIX_SCROLL_PATCH_OFF=1`) nothing is
recorded and a draw pays one check; on, a frame pays one entry per row (a clone of the id, three ranges and a content mask).

**The mark.** `ListState::scroll` notes that a list scrolled (`Window::note_list_scrolled`) beside the `cx.notify` it already makes; the
next draw consumes it. A list moved by anything else (`scrollToItem`, a write) is not marked.

**The classifier** (`Window::classify_scroll_patch`, called by `draw` before the new frame is built, and not for a patched tick) works from
the frame shown: the list whose position is not the one its frame recorded, how far its rows move (the difference of the positions
rounded half up to a device pixel, which is how `prepaint_items` places a row), and the runs. Every check runs. The first of these that
holds, in this order, is the frame's reason (`getPatchCounters().scrollPatch.reasons`), and each
that holds is counted in `held`, so what else would stop the frame is known too:

| Reason | It holds when |
|---|---|
| `Other` | the owner has no whole frame shown (no gate, planning off, a layout-only pass since, an element that follows the clock), the frame has no list, more than one list moved, the list is settling its position (a reset, a pending scroll adjustment, following its tail), or the window was resized |
| `Edited` | the tree's root revision is not the one the frame shown was built from (a commit), a view other than the list's was notified, the window was refreshed, or a source other than the scroll that moved differs from the frame shown (a press that restyles with `:active`, the focus, a selection, a measurement, a link, a command, a custom element, the scroll of any scroller other than the one gpui moves the content of, such as one inside a row that a script moved: the owner says it, below) |
| `Membership` | a layout at the new position would build a row the frame shown did not paint, or measure one (`ListState::rows_needed` replays the walk of `layout_items` over the rows already measured; a row that only leaves is fine, because its operations stay and the clip hides them). The rows of the overdraw that are not measured are measured first, inside the draw, so only a row that shows with no size holds it ([slice G3d](#overdraw-measured-and-rows-built-again-slice-g3d)) |
| `Hover` | the pointer moved since the frame shown. A pointer that did not move is not a reason whatever rows come under it: a scroll does not recompute the hover, which follows when the scroll ends ([scroll.md](scroll.md#the-hover-under-a-still-pointer)). `hoverOnly` counts the `Hover` frames that nothing else stops: eligible with the pointer where the frame shown had it |
| `Place`, `Region`, `Clip` | `Recorded::place` would not put a row there (a `Region` or `Clip` miss of a row that stays is built again in the translate when the list has a builder, which Ghia's lists have, though since [slice G4a](#a-row-of-a-list-is-recorded-for-its-travel-slice-g4a) a row of a list does not miss `Region` while it shows, so for them only `Place` holds the frame, [slice G3d](#overdraw-measured-and-rows-built-again-slice-g3d)): what it reads of its surroundings differs in more than the offset (a scale factor that is not a power of two, an exact or rounded clip around, a general transform), the region the row was recorded in no longer covers the clip around it, or a rounded clip in it meets the clip differently (`ReplayKey::relocates_by`, `RelocationInfo::fits`, asked of the recording by `RetainedState::would_place`). `held` also counts `Region.top`, `Region.bottom` and `Region.side`: the edge of the clip the moved region leaves bare (the rows moved up by more than the overscan leave the bottom bare); a root of a `div` scroller that is clipped away, with its reach, where it is and where it goes is not held for a `Region` miss, see [A `div` scroller](#a-div-scroller-slice-d1a) |
| `Focus` | the frame shown, or a layout there, builds a row outside the viewport for the focus it holds |
| `A11y` | the frame shown has no accessibility tree to edit, or a screen reader came or went since it: the platform is told of a tree that is built or of none by a frame built whole ([the tree](#the-accessibility-tree)). A tree that is built is no reason; and a `div` scroller's frame is still held by it (it has no row runs to say which nodes its offset moves) |
| `ScrollAnimation` | a smooth scroll, or a scrollbar that thickens or fades and is not a list's (a list's fades by thumb repaints, which the owner does not say), has frames of its own (the owner says it) |
| `Clock` | something that follows the clock has a frame to draw: a tick was requested for this draw (`Window::request_tick`: a transition, a keyframe animation, a motion value, the blink of a caret, a hover paint), or the owner says its last frame asked for another (`ClockAsked`, published by the frame that ran: a transition, animation or motion running, a motion value that wants frames), unless all of it is a colour transition that runs in rows of a list that the translate builds again ([below](#a-row-of-a-list-that-runs-a-colour-transition)). A translate builds nothing, and `draw` takes the tick (`patch.tick`) before it classifies, so a translate that took it would leave nothing to ask for the next frame and what runs would stand still until a frame built whole. The tick is kept as a flag of the draw (`ScrollPatchWindow::ticked`) and refused, not left set, so the tick is drawn by the frame that is built whole |
| `Thumb` | the thumb of a bar cannot be put where the scroll puts it ([The thumb](#the-thumb)): the bar of a list would be painted at another alpha, size or track than the frame shown painted it, would appear where the frame shown painted none, or is painted in a way that cannot be moved in place; or a bar of a scroll container is due a frame (`scrollbar::container_bar_stale`, said by the owner's gate). `held` also counts `Thumb.size`, `Thumb.alpha`, `Thumb.appear` and `Thumb.track` |
| `NotRelocatable` | a row of the frame shown has no run (it is not a relocatable root, or holds several: the runs are not the rows), a run has no recording, or its recording cannot be put elsewhere (built late, a hole, a position kept past the frame). `held` also counts `NotRelocatable.noRun`, `.noRecording` and `.unmovable` |

A frame with none is *eligible*. The owner's part (`Window::set_scroll_patch_gate`, `retain/scroll_gate.rs`) is `Edited` (the root's
`subtree_revision` against the one `Retain` published when it last recorded a whole frame, or a tree locked by an update),
`ScrollAnimation` (`scroll::animating()`, `scrollbar::needs_frames()`), `Clock` (`ClockAsked`, set by `GpuixView::render` and `continue_after_patch` from what they ask `request_next_frame` for), `Thumb` (a bar of a scroll container that is not a list's painted at an alpha or thickness
the clock has since changed, `scrollbar::container_bar_stale`: a translate builds no bar, so it would leave the end of its hold unseen) and `Other` (nothing to translate from). The hover under a still pointer is not the owner's to answer: it is not recomputed by a scroll. The view notifies for sources other than the tree (a press that restyles by `:active`,
a selection, a measurement, a link, a command, relevance: `events/listeners.rs`) with the same entity as the list's notify, which the tree's
revision and the queue of views cannot tell apart, so the gate also asks what a tick asks: `GpuixView::with_sources` reads the sources as
`preview_tick` does (the code is the same: `preview_tick` is `with_sources` and `Retain::preview`), and `Retain::sources_changed` is a peek of
`compare_sources`, the part of `compute_deltas` that no clock moves, with the hover chain left out as a tick leaves it: anything it finds, or a measurement, a link, a command, a relevance or a hover restyled by paint that no frame has drawn,
is `Edited`. The gate is given the `App` for it (`Window::set_scroll_patch_gate`) and reads the view only when it is not being updated.
What it cannot read (the view or the pointer state in use) is a change. A running motion, a transition or an animation is not a source
but a clock, which is `Clock`.

**The check.** After a frame is drawn whose prediction was eligible, `settle_scroll_patch` compares what it built with the prediction:
the rows it painted, a run for each, each put from its recording (not built) and moved by the delta the prediction gave. A difference
is `scrollPatch.mispredicted`. It is the check the translate relies on, so it is the number to watch for the classifier having been wrong; a frame that the translate draws is not built, so it has nothing to be compared with (the verifier does, see below).

`getPatchCounters().scrollPatch` is `{ frames, eligible, mispredicted, hoverOnly, patched, applyDeclines, reasons, held }`, `applyDeclines`, `reasons` and `held` keyed by the names above (`applyDeclines` by [why a translate declined](#the-translate))
(all of them, zero included; `held` also has the causes `NotRelocatable.noRun`,
`NotRelocatable.noRecording`, `NotRelocatable.unmovable`, `Region.top`, `Region.bottom` and `Region.side`). `setScrollPatchEnabled(false)` on the test renderer or `GPUIX_SCROLL_PATCH_OFF=1` turns the bookkeeping, the
count and the translate off. The pixels, boxes and hits are the same either way (`scroll-patch-classifier.test.tsx`, `scroll-patch-translate.test.tsx`). Under `GPUIX_RETAIN_VERIFY=1` a frame that replays rows is built a second time whole and that build is the frame shown, so its rows are not replayed and the next frame is `NotRelocatable`; the cases that need an eligible frame skip there.

**Measured** (the mailbox proxy of ghia-bench on the test renderer: 360 wheel events of 30 px down and 360 up over rows of 72 px with a hover style, `PHASE=scroll A11Y=0 bun run profile-mailbox`, release addon, no screen reader as a bench run has). Before the refinements (the commit that introduced the classifier): none of the 720 frames eligible; first reasons `Membership` 356, `Hover` 338, `Edited` 26; `held` `Hover` 691, `Membership` 382, `NotRelocatable` 301, `Region` 297, `Edited` 26. Now **328 of 720 are eligible, none mispredicted**; first reasons `Membership` 356, `Edited` 26, `Region` 6, `Hover` 4; `held` `HitboxChain` 691, `Membership` 382, `Hover` 300, `Region` 297 (`Region.top` 150, `Region.bottom` 147), `Edited` 26, `NotRelocatable` 0. What changed:

- **`Hover` was the hitboxes of the children.** The pointer at a fixed point meets another hitbox after almost every 30 px (the avatar, the texts and the row all take it), and only the row has a `hover` style, so what restyles is the pointer changing rows: every 72 px, 300 of the 720 frames. The 691 are `HitboxChain` now and stop nothing.
- **`NotRelocatable` was a run for each root nested in a row that was built.** The frame that brings a row in builds it, and the six `retained` roots inside it (four in the row and two in them) were prepainted inside the recording of the row, where a root keeps no recording of its own; each had a run (`replayed` false, no recording), and the frame shown that built a new row was `NotRelocatable` (300 frames: the row that came in, the last after a scroll down and the first after one up). The row roots themselves always had a movable recording. A root prepainted inside the recording of another is no run now.
- **`Region` is a row that moved more than the overscan since it was recorded.** (This is the measurement of the region as it was then, the clip inflated by the overscan; the region of a root now reaches its whole kept trip, [retention.md](retention.md#moving-a-recording-translated-replay), and no row that is kept and shows leaves it.) The overscan is half the viewport (358 of 716 px, `Scroller::overscan`), so a row recorded where it came in has its region used up after 360 px (12 ticks): it is the row at the middle of the viewport (index 5 and 6 of the rows shown when scrolling down, 4 when scrolling up) that the next frame would build late (`retained.relocationMisses.Region`, 0.8 a tick), and once again 360 px later near the edge it leaves by (rows 0 and 1 down, 9 up). 581 row runs in 297 frames, `Region.bottom` for the rows that moved up and `Region.top` for the rows that moved down. Not a row that just came in with too little overscan: a row that traveled farther than the overscan reaches.
- **The three coincide.** Rows come in every 72 px, the pointer meets a new row every 72 px and a row has traveled 360 px (five rows) every 72 px: in this proxy `Membership`, `Hover` and `Region` hold on the same frames, so `Membership` alone is 382 frames, `Membership` or `Hover` 386 (`Hover` alone adds 4, both 296), and `Membership` or `Hover` or `Region` 392. `Region` is the first reason of 6 frames only. With the old `Hover` (`HitboxChain`) the union with `Membership` is all 720. A row coming in at an edge (`Membership`) is what stops the other 382, and a translate that builds that row is the next step.
- With the pointer in the scrollbar gutter of the list (`SCROLL_X=637`, outside the hover-styled boxes of the rows) `Hover` holds for 1 frame, and 323 are eligible: the scrollbar fade made 9 of the frames `ScrollAnimation` first (19 held), measured before a step of the fade became a thumb repaint.

With the test window's pretend screen reader on (`A11Y` unset), `A11y` used to hold 719 of the 720 and none was eligible (instructions per tick: mean 6.770M, median 5.272M); since [the translate edits the accessibility tree](#the-accessibility-tree) the screen reader is no reason: 693 of 720 are patched, as with `A11Y=0`, `applyDeclines` is empty, mean 5.491M, median 3.670M (`A11Y=0`: 5.297M and 3.521M), and the tree after each step is the one a frame built whole has (`scroll-patch-a11y.test.tsx`, `membership_patch_tests.rs`, both under the verifier). Without a screen reader, instructions per tick (whole `drawFrame` plus input, two runs each back to back): 11.83M and 11.82M on, 11.58M and 11.63M with `GPUIX_SCROLL_PATCH_OFF=1`: the recording and the classification cost about 0.2M a tick (1.9%), the hit tests of the hover included.

### The translate

A translate's damage is a shift of the list's pixels (what the platform copies) and the residual it draws, not the list's rectangle: [partial redraw](paint-and-transforms.md#partial-redraw).

`Window::apply_scroll_patch` runs right after the classification, at the top of `Window::draw`, for a frame the classifier called eligible.
It works from the runs of the frame shown, not from its operations moved by the offset: a row of the list was recorded in a region
(its overscan past the list's clip) and a replay puts the recording where the key says and cuts it by the clip around, which is not
what the frame shown cut moved by the offset would be. So for each row it makes again what a replay at the new place makes:

- **The scene.** The operations the recording holds (`PaintRecord::operations`) go through `TranslatedOperations` with the total delta (how
  far from its recording the frame shown had the row plus the scroll, in device pixels, exactly as the relocation of a replay counts it:
  `ListState::scrolled` rounded half up) and the content mask the row was painted under (the list's clip is in it; `ScrollRun::paint_mask`),
  the same iterator `Scene::replay_translated` puts a relocated replay into the scene with, and overwrite the row's range of
  `Scene::paint_operations` (`TranslatedOperations::overwrite`, one operation at a time into its slot: no vector of the translated operations is made). The scene is then made again from the log with the draw orders worked out again (`Scene::rebuild_moved`;
  `rebuild_from_operations` reuses the orders of the log, which holds for a patch that changes how operations paint and not where).
- **A row that is clipped away where it was and where it goes is not written.** A `div` scroller mounts the overscan of TanStack (10 rows each
  side, painted and cut by the clip), and the translate used to overwrite those rows' operations and take their extents twice for the damage:
  a share of the tick that grows with the mounted rows. `ScrollRun::is_clipped_away_at` (zed `scene.rs` `RecordedReach`) tells it from the
  recording alone: the union of what the recorded operations draw, or open a layer for, moved by the delta and cut by the clip, one pixel to spare.
  A run for which that is empty before and after keeps its operations as the frame holds them (clipped away, so the scene places nothing for
  them and their extents are not taken for the damage), and everything else of the move still runs: `run.delta`, `reach`, the hitboxes, `scrolled_to`, the tape shift of the moved-roots callback. The
  total a later translate puts it at is made from the recording by the absolute delta, so the stale operations carry nothing. Not told by a box,
  so written as before (`RecordedReach::Unsaid`): a recording with a group, a surface or a native surface; an operation that draws, or a non-empty
  `StartLayer`, under a mask that replaced the one around it and that the clip does not cut (`Replaced { derived: false }`); and any `WidenGroups`, an empty box
  too, because it unions its box into the content mask of every open group, so an empty rectangle at a point still widens a group to the point and a skipped
  run would keep the old point where a build has the new one. Measured (mailbox proxy, `PHASE=scroll A11Y=0`, 3 runs each, translated ticks of the
  div scroller): 6.30 to 6.37M instructions before, 5.45 to 5.46M after; the plain list is unchanged (3.4M), it paints no row beyond its clip.
- **The scene does not replay what such a row holds either.** A run the translate leaves unwritten is flagged (`ScrollRun::unpainted`, cleared for every
  run at the start of the next translate, so only the translate that found it hidden says so), and after the splices (which move the operations of the roots
  that stay, and build the ones that come in unflagged) `Scene::rebuild_moved(unpainted)` is given the ranges of the flagged runs. It makes the scene again from the
  log as before and, for each range, only counts its operations as replayed (`rebuilt`, whose total is asserted) instead of putting them in. The operations stay in
  the log, which a later translate that brings the root back overwrites from its recording, and `rebuild_from_operations` (the slots of a patch) still replays all
  of them. Why nothing observable changes: what the frame holds of a hidden root is operations that draw nothing and order nothing
  (`PaintOperation::changes_no_pixel_or_order`, the same test the write asserts: a primitive the mask clips away, a pending glyph, empty layers, marks), and
  replaying such an operation puts nothing in a typed vector, takes no draw order from the bounds tree (so the order log, `bounds_inserts` and the sort are the
  same), opens nothing a primitive is ordered by and leaves the group, layer, text-clip and replaced-mask stacks as they were because the range is balanced
  (`operations_are_balanced`, asserted in debug builds with the rest). A run with a group, a native surface, a surface or a `WidenGroups` is `Unsaid`, so never hidden.
  Nothing indexes the rebuilt vectors by an operation's place after a `rebuild_moved`: `op_slots` is not made by it (it is made by `rebuild_from_operations`
  with `track`, which skips nothing, and asserts it), damage works from the extents of what was written before the rebuild, a sprite's atlas tile and a pending
  glyph live in the operation and not in the vectors, and hit testing and the accessibility tree read hitboxes and nodes. Counted in zed's
  `ScrollPatchCounters::roots_unpainted` and `operations_unplayed` (not in the napi counters, so the perf gate's counts are unchanged). The tests are
  `roots_the_scene_does_not_replay_come_back_into_view_as_the_frame_built_whole_after_many_translates` (`scroll_patch_div_tests`: down, back and down again, compared with the
  frame built whole at every step) and `a_scene_made_again_without_the_operations_of_a_clipped_away_root_is_the_scene_that_replays_them` (`scene`).
- **What a hidden root still costs, and why it is not skipped.** The hitboxes are put (a hitbox is not covered by the reach of the operations: an element that
  paints nothing still has one that the pointer can be on, and a hit test and the verifier's reachable hitboxes must equal a whole build), `scrolled_to` and its
  handles (the text layouts and scroll handles a root holds outside the frame, read by the next bounds read), the root's tape shift and the verdict
  (`would_place`: a root whose key or clips no longer fit the place is built, and only a build says what a hidden root's hitboxes are then). What was
  not needed is made lazy: `plan_div_moves` no longer makes the map of every hitbox of the frame for each translate, only for the root that a stacking context
  took the hitboxes of, one that comes in or one that leaves (a root whose run holds its hitboxes, in order, is put by the range as a row of a list is, which
  `plan_run_move` checks by id), and the hitboxes no root holds are found by one scan for their ids (`hitboxes_with_ids`).
  Measured (mailbox proxy, `PHASE=scroll A11Y=0`, 2 runs each, instructions per tick): the `div` scroller's translates 5.01M to 4.29M (pure moves) and
  11.75M to 11.21M (rows come in and go), the plain list unchanged (3.4M and 6.3M); the scene's replay is now what the list's is (1.39M), and the roots'
  hitboxes, the verdict and the plan (about 0.25M more than the list's for 30 roots instead of 11) are what a hidden root still costs.
  The splice of the operation log is the other cost a hidden root keeps: a row that leaves the front of the scroller and one that comes in at its end are
  two `Vec::splice`s of `scene.paint_operations`, and the one at the front moves everything after it (a `PaintOperation` is several hundred bytes), about
  5300 operations in the `div` (46% of them a hidden root's, which stay in the log balanced, drawing nothing) against 2500 in the list: 0.58M a membership
  tick against 0.32M. Batching the two changes nothing (the move of the tail after the entering row is the small one), and a log without the hidden
  roots' operations, or one that does not move the tail (a gap, or a smaller `PaintOperation`), is a change of how the log is held, which no slice of the
  translate has made.
- **The hitboxes.** `Hitbox::relocated` of the recorded hitboxes with the total delta and the prepaint mask, keeping the id and the parent
  of the one in the frame. `hitboxes_changed` and the hit test at the pointer are redone (`mouse_hit_test`), as a draw does; the cursor
  is asked again.
- **The root.** `RetainedState::scrolled_to` sets the delta the root is put at and runs `Relocation::apply` (the handles of text layouts and
  scroll handles, `note_relocated`). What the roots wrote into the registries is moved once for the whole translate, not once per root: after
  every root has its delta, gpui calls the owner's `Window::set_scroll_patch_moved` callback with the shift (the same for every root) and the roots that
  have a replay listener, clipped away ones among them, and Ghia's (`install_scroll_gate`) calls `TapeStore::shift_all`.
- **The list.** The run keeps the new delta and the list's `ListFrame::scrolled` the new position, so the frame after (a translate again, or
  a classification, or a whole frame) is from this one. `ListState`'s own position was set by `scroll()` and the list's scroll listener
  measures from the layout of the frame shown, which a translate does not change.
- **After.** The window is current as after a draw: layout current (`mark_layout_current`), presented, the dirty flag cleared. The
  view that scrolled is taken off the invalidator's queue (`Invalidator::take_views`): left there, the next tick would decline for a pending view (`PatchDecline::PendingView`) and be drawn whole, as the caret's after a scroll was. Under the verifier it stays, for the frame built whole after the translate to take. A wheel event notifies the view of its list and a tick may be pending when it arrives (the hover the last translate left, which a window requests from the draw that moved the rows, so the wheels of a gesture each meet one): that draw is the tick's patch first and the wheel's translate after it (`translate_follows`), as a restyle and a scroll are. `Window::only_the_scrolled_list_is_queued` lets the patch (`patch_frame`, `prepare_patch`) through when the only view queued is the one the scrolled list named; any other queued view still declines `PendingView`. The tick that the patch drew is not held as `Clock` by the translate, and the patch consumed the hover paint that the gate would call an edit. The test renderer resyncs a hover from the next frame callback, which leaves the tick drawn before the next wheel; `setHoverResyncByFrame(false)` (`HOVER_RESYNC=live` in the scroll proxy) resyncs it from the draw as a window does. Ghia follows the hover with the resync the pointer
  frame schedules after a draw (`Window::set_scroll_patch_settled`, run deferred): the hit test is of the frame that moved. The same callback runs the
  sweeps that a painted frame runs from the canvas `observers::frame_sweep` (`onLayout`, `ResizeObserver`, `IntersectionObserver` and the `content-visibility: auto`
  elements, `observers::sweep_after_translate`): a translate paints nothing, so nothing else would read the boxes it moved, and an `IntersectionObserver` on a row
  would be told of a row that came into view with the next frame built whole.

Everything that can decline is checked before anything is written (the plan keeps, for each row, the recording it holds by reference, and the writes are made from it). A row whose state or recording is gone, that hands elements to a stacking context, or
whose operations or hitboxes are not as many as it recorded (a hidden row records none) declines the whole translate
(`applyDeclines`: `Recording`, `Operations`, `Hitboxes`, `Runs`, `Window`, `A11y`), and the frame is built whole in the same draw, with the
prediction still checked afterwards. `Window` is a draw that is a layout pass, measures, or runs inside the dispatch of an input.

**Layout and reads (what was chosen).** A bounds read after a translate does not lay out again and sees the moved rows: the registries
are made complete rather than left to a layout pass, so the window is marked layout-current as after a drawn frame. They are
`Roots`-aware: each registry write remembers the list of its tape it was made into (`tape::owner`) and a list nested in a root is found
through the parents the tapes record, so `TapeStore::shift_all` moves exactly what each root and the roots nested in it wrote, by the shift and
not to an absolute place: the boxes of `getBoundingClientRect` (the replays that put a root back are further by it; the boxes a frame
wrote for a root it built are moved where they are kept), the matrices of the text registry and the start regions (a press hits the text
where it is), and the replays that have not been read. The paragraphs and the text layouts move by their handles. A registry that gains
a writer has to be shifted here. The cost is what the moved roots wrote, not the registries: `shift_all` takes the lists each root holds
(`Roots::lists`) once and each registry finds the writes of those lists through its index by list (`Layered::shift`, the index `replace`
keeps; it is made once, on the first shift after a write or a splice changed the registry, and a translate that only moves roots keeps it),
and the live boxes by looking the lists up, so a translate that moves 30 roots of a page no longer walks the page's registries 30 times.
The tape of a root that is clipped away is shifted all the same (the boxes of an overscan row are readable, and a div translate asks it
of every root of the scroller, hidden ones too), so the work is an entry for each root and the entries allocate nothing in the steady
state: the boxes and lists of each root go in a scratch set kept between translates. A shift of the offset instead of every entry was not
taken: the observers read the registries after every frame, which would make the pending offset land on each. The alternative (leave
the window dirty so that the next read lays out) was not taken: a dirty window is
drawn again whole by the frame loop.

### The accessibility tree

With a screen reader connected a frame sends the platform a whole `TreeUpdate`, and a translate builds no tree, so for a long time `A11y`
held every frame (719 of 720 wheel ticks of the mailbox proxy with the test window's pretend screen reader, none translated: VoiceOver users
had no translate). A translate now edits the tree the frame shown sent (`window/a11y/scroll.rs`), as it edits the scene and the hitboxes:

- **What the frame shown has.** The tree a frame sent is kept (`A11yDebug::last_tree_update`, which the debug dump reads), and `A11y::tree_sent`
  says the last frame sent it. The classifier holds `A11y` (`A11y::can_follow_scroll`) only when no tree is there to edit: a screen reader
  came or went since the frame shown (`would_be_active` differs from what that frame built), which a frame built whole tells the platform of
  (activation also asks for a refresh). A measure pass is no frame and leaves it alone.
- **A row's share of the tree** is in its recording, which a replay writes: the prepaint's `A11yRecording` holds the nodes (with bounds as
  recorded) and their `top_children`; the paint's holds the action listeners of the nodes.
  `RetainedState::a11y_parts` gives both, and a row with no recording of them (it was recorded while no tree was built) declines the translate
  as `applyDeclines.A11y`.
- **A row that stays** has the bounds a replay gives it: the node of the tree with its bounds set from the recorded node moved by the total
  delta (`moved_bounds`, the arithmetic of `A11yRecording::replay`, so the tree is the same to the bit), and `node_bounds`, which
  `ScrollIntoView` and a press are answered from, moved by the same delta. **A row that leaves** is cut out of the tree, its entries out of
  `node_bounds`, `focus_ids` and `action_listeners`. **A row that comes in** (or a row that stays and is built again) is built in the scratch
  frame with its own tree builder and maps (`A11y::begin_rows_scratch`, which puts away the ones of the frame shown), so its recordings are
  made with a tree on, and what they hold is written when the translate is. The rows' nodes are one contiguous block of the retained vector
  (the order a frame built whole pushes them in, so the debug dump numbers the nodes as the build does), which is replaced; the node the rows
  hang off lists its new children, in the order of the list. That node is found in the tree and not in the recordings (a row built in the
  scratch frame hung off the scratch builder's root, and hangs off the tree's node now): the first node after the block that lists the
  first of the rows' top children.
- **What is not a translate:** the tree is checked before anything is written (`plan_scroll`, `applyDeclines.A11y`), after the rows that come
  in were built and forgotten. Tests are named per item (unit = `window/a11y/scroll.rs`, window = `membership_patch_tests.rs`). The checks of the
  unit tests were each removed in turn and the tests failed (the focus, relation, author id, active descendant, order and block checks, and
  the ask that a replay carries); the window tests were mutated for the ask only:
  - a row that leaves or comes in holds the focus (what it recorded, or the tree's focus on one of its nodes): unit. A focus in a row that
    stays is a translate: unit and window;
  - a row that comes in names a relation (`aria-labelledby` and the others resolve against the whole tree, which the scratch builder does
    not have): unit only. **Known follow-up, left as it is:** such a row could be resolved against its own authors and the tree's, as the
    `<label for>` of a control in the row would be; for now a row that comes in with a relation of its own is a frame built whole;
  - a row that leaves or comes in claims an author id that a relation of the frame names (`A11yNodeBuilder::relation_targets`: the author
    ids the last finalize found in a relation, found or not, so a row that comes in under an id nothing had yet resolves what it would
    not have): unit, and window for both a row that leaves and a row named before it is built. Ghia gives every DOM `id` an author id, and
    a `<label>` one for the control it names, so an id that nothing points at is no reason and a list whose rows have `id`s translates
    (window);
  - the tree has an active descendant: unit. A row that comes in and asks to be one (`aria_active_descendant`, noted in its recording as
    `asked_active_descendant` even when the scratch tree, which has no focus, drops the claim) under a focus on the list's node or above it
    (`A11y::is_inside`, a walk down from the focused node over the retained nodes, which follow their children): unit and window. A focus
    there with no row that asks costs nothing (unit and window), and neither does one beside the list (unit). `recording.active_descendant` is
    not asked of a row: one that claimed it is in a tree that has one, and the scratch builder never lets a row claim;
  - a row has no recording of its nodes (`RetainedState::a11y_parts`): window. The rows' nodes are not where the tree has them in the order of
    the list, the node they hang off is not found, or it lists the rows in another order: unit.
  Ghia never calls gpui's `aria_active_descendant` (its `aria-activedescendant` is a relation, resolved to the focus at the end of the
  frame), so the active descendant checks are only for an embedder of gpui; they are there because the scratch builder could not decide them.
- **The platform** is told of what changed in an update of its own, with no `tree` (the nodes that moved, the nodes that came in and the node
  that lists the children); what the root no longer reaches is dropped by the adapter. `getShownA11yTree` (test renderer) reads the retained tree
  without the flush that `getA11yTree` makes and that draws a frame built whole over it.
- **The verifier** compares the tree the translate left (`A11y::describe_shown`: the nodes in order and the focus) with the frame built whole
  after it, with the maps (`describe_whole`) it already compared. The debug dump (`last_node_info` of debug builds, the frame's tab stop
  count, node count and number) follows the edit.

**The thumb** (`Window::paint_scroll_thumb`, zed `window/scroll_patch.rs`; Ghia `scrollbar.rs`). A list's overlay scrollbar paints its thumb
over the rows, and a scroll moves it. The bar paints the thumb through `paint_scroll_thumb(list, quad, plan, moved)`, which paints the quad and
notes, for the frame, the one scene operation it left (a `ScrollThumb`: the operation, the bounds it was painted at, and the owner's two closures),
or that the bar painted none (not shown, or the content fits). A thumb painted under a general transform, or inside the recording of a row, is not
tracked and is `Thumb.track`. Before the frame is built the classifier asks `plan` of each bar of the frame shown, with the list already at its new
position, and `plan` answers with the bounds the thumb goes to, `None` if it does not move, or a `ScrollThumbMiss`, which is a cause of `Thumb`. "Does not move" is against where the thumb is drawn now, which `plan` is given (`ThumbPaint::Quad::bounds`: where the frame shown painted it, or where the last translate put it), and not against where the whole frame painted it: a scroll that brings the thumb back to the whole frame's place after a translate moved it away moves it back.

- `Thumb.alpha`: the bar would be painted at another alpha than the frame shown painted it (a step of the fade, or a hold that has ended). A scroll
  that moves the offset starts the second of the hold again, so a bar that was whole stays whole; one that is held by the pointer or dragged is whole;
  a classic bar is. `plan` runs the prepaint's own arithmetic at the clock's instant (`State::activity`, the same function prepaint uses).
- `Thumb.appear`: the bar was not painted (alpha 0) and the scroll would show it. The first wheel of a gesture after the fade is a whole frame.
- `Thumb.size`: the thumb would be longer or thicker (the pointer's thickening has not ended), or the bar would end or begin to have a thumb.
- `Thumb.track`: the strip, the range or the inset of the bar is not the one painted.

`plan` lays the bar out with `lay_out`, the function prepaint calls, and the rectangle with `bar_rect`, the one paint calls, so a thumb is where the
frame built whole would put it. What the frame shown painted is captured by the closure at paint time (`ShownBar`), not read from the bar's state,
which a pass that only lays out may have advanced since. When the rows are moved, each thumb that moves has its quad made again at the new bounds as
`device_quad` makes it (snapped to the device pixel, placed by the offset the painted one had, so a rect of the same size can be a pixel taller after
the snap, as it is in the build) and written over its operation; the scene is made again once for the rows and the thumb. An operation that is not the
quad the bar noted declines the translate before it writes (`applyDeclines.Thumb`). The hitbox of the bar is its **track**, which does not move
with the thumb, so a scroll moves no hitbox of the bar.

Then `moved` runs for every bar: what the prepaint would have taken from the new position (`move_thumb`): the offset the bar saw, the start of the
hold (`last_active`, so a bar scrolled by a run of translated frames holds a second after the last of them and does not fade at the end of the
second after the first), who holds it, the layout the pointer listeners read (`thumb_start` decides whether a press grabs the thumb or pages), and
the timer for the end of the hold. The timer runs on the clock's instant, since a frame that builds nothing has no `now` of its own.

**The check.** Under the retention verifier (`GPUIX_RETAIN_VERIFY=1`) a translate is followed by the frame built whole at the same instant
with every subtree built (as a patched tick is), and `verify_scroll_patch` compares what the translate made with it: the primitives of the
scene with their draw orders (the thumb is a primitive of it), the frame (the scene's operations, every reachable hitbox by value with its parent, tab stops, the dispatch
tree, cursors) and what Ghia keeps outside the frame (`set_scroll_patch_registries`: the painted boxes, the text elements and the start
regions). A difference is a retention mismatch and fails the tests that run under the verifier. The frame built whole is built from every
subtree, so the rows it records are `direct` and not movable: the frame after is `NotRelocatable`, and a verified run has about one
translate for each wheel after a frame that was not verified.

**Measured** (the mailbox proxy, as above, release addon, three runs of each back to back; instructions per tick are `input + clock + drawFrame` and
include every thread). With the list's scrollbar hidden (`SCROLLBAR=none`): 328 of 720 frames are translates, all 328 patched, none declined, none
mispredicted. Per tick, mean 12.35M, 12.32M and 12.32M with the translate against 12.21M, 12.20M and 12.20M with `GPUIX_SCROLL_PATCH_OFF=1`; the patched
ticks cost 9.10M, 9.04M and 9.03M, the same 328 ticks cost 9.19M drawn whole, and the other 392 ticks (a row comes in, a hover, the first
frame after a commit) 15.07M to 15.16M against 14.75M whole. With the default scrollbar every frame holds `Thumb` (0.96 of them; 0.46 first), none is patched and the mean is
12.43M to 12.48M against 12.23M to 12.25M (the classification, 0.2M). **The translate as built saves almost nothing in this proxy** (about 0.1M
of the 9.2M of an eligible tick): the frames it replaces were already the cheap ones, a replay of the rows with nothing built, and the scene is
made again from the log in both (`rebuild_moved` is most of what a patched `Window::draw` does in a profile of the run, `boundsInserts` 255 a tick, the
same as the replays'); what remains of the tick is the page's present and the JS side. What a translate can save is the scene work, by moving the
primitives of the rows in the typed vectors and keeping the draw orders where the overlaps of the moved bounds with the rest are the ones the log
recorded, and the 15M ticks, which are slice 3's (the row that comes in and the hover). After the scene stopped copying each primitive eight times ([What a replay costs](retention.md#what-a-replay-costs)) the same runs cost 9.77M to 9.80M a tick with the translate, the 328 patched ticks 6.46M and the other ticks 12.5M to 12.6M, 10.00M with the default scrollbar; against 9.75M to 9.77M with `GPUIX_SCROLL_PATCH_OFF=1`, so the translate saves nothing here: both draws make the scene again from the log. The translate had collected the translated operations of every row into a vector and then copied them into the frame (2.2M of a 6.5M patched tick, half of it `memmove`); written straight into their slots they cost 9.30M to 9.33M a tick, the patched ticks 5.37M to 5.42M and the other ticks 12.59M to 12.60M, so the translate now saves about 0.45M a tick against 9.75M to 9.80M with `GPUIX_SCROLL_PATCH_OFF=1`.

**Measured, slice 2b** (the same proxy, `PHASE=scroll A11Y=0`, the default scrollbar, release addon, two runs of each before and after):
before (the build at `cef50f98`): 0 of 720 ticks patched, every frame holds `Thumb` (691 of 720, 328 of them first), mean 9.629M and 9.645M a tick
(scroll down 10.30M, up 8.96M); after: 328 of 720 patched (the same 328 as with `scrollbarWidth: "none"`), none declined, none mispredicted,
`Thumb` held once (`Thumb.appear`, the first wheel, which shows the bar), mean 8.981M and 8.993M (down 9.62M, up 8.34M), the patched ticks
5.01M and 5.06M, the other 392 ticks 12.31M and 12.29M. The mean falls by 0.65M a tick, 6.7%; the patched ticks cost about as much as with the bar
hidden (5.4M in the previous measurement). The 392 ticks that stay whole are the rows coming in at an edge, a hover and the
first wheel after a commit, slice 3's.

**Not in 2b.** The row that comes in at an edge (`Membership`: a layout that builds a row, slice G3 below), and the hover that changes what is under the pointer (`Hover`).

### A `div` scroller (slice D1a)

A wheel over a `div` scroller (`overflow: auto` or `scroll`, one with a `ScrollHandle`) is classified like a list's: `Div`'s wheel listeners say
`Window::note_scroll_moved(view)` (the same mark as a list's), and the draw that follows classifies the frame as a list's is: a pure move of what the scroller's roots recorded is drawn as a translate, builds nothing, and shifts the
scroller's pixels on both axes (`ShiftPlan` takes `shift.x` too). Code: zed `window/scroll_patch/div.rs`; the wiring in `elements/div.rs`.

- **Runs.** The relocatable roots painted inside the scroller are runs, as the rows of a list are, numbered by the order they are prepainted in. A
  root that is lifted into a stacking context (every positioned element is, in Ghia's window: TanStack's rows and the box that holds them) has its
  hitboxes taken out of the frame where it noted them and put elsewhere by the context, so a div run keeps the **ids** of its hitboxes
  (`ScrollRun::hitbox_ids`) and a translate finds them in the frame by id. A root that culling left out is a run with an empty recording
  (`RetainedState::is_recorded_culled`): it moves nothing.
- **`DivFrame`** (in `rendered_frame.scroll.divs`): the offset the content was built at, the clip around the children, the children culling left out
  with where it looked for each (`Window::lies_outside_the_mask` notes both reaches), the hitboxes the content inserted that no root holds, and the
  operations its paint left (and the ones a stacking context painted for its lifted children that are no root). A splice of the frame marks it stale
  (`Other`: the next frame is built whole, except for what [a removal or an addition](#roots-that-leave-and-come-into-a-div-scroller-slices-d2a-and-d2b) edits: the ranges are carried over).
- **The classifier** (`Window::div_verdict`) runs the checks of a list's (`Edited`, `Hover`, `Place`, `Region`, `Clip`, `A11y`, `ScrollAnimation`,
  `Clock`, `Thumb`) with the shift on both axes, and new causes of `NotRelocatable`:

| Cause (`held`) | It holds when |
|---|---|
| `NotRelocatable.entered` | a child culling left out (it was apart from the clip by the overscan) would not be apart at the new offset and is not a relocatable root the embedder can build (`Window::set_scroll_patch_builder`): it has to be built, so the frame is built whole and never paints it empty. A culled root that comes into reach is not this: see "A culled root that comes into reach is built where it is" below |
| `NotRelocatable.unrooted` | the content painted an operation no root holds that is not a quad or a shadow under exactly the scroller's clip (text, a path, a sprite, an underline, a surface, a caret, a group or a quad under a mask or transform of its own), or inserted a hitbox no root holds that is not a plain box under the scroller's clip. A plain element's hitbox, quad and shadow (the box that holds the rows, a background behind them, a divider between them) are moved by the shift. So is anything an anchored element that is not deferred, not in a root and inside the scroller paints: the window places and flips it, which the shift does not do (a deferred one is drawn outside the scroller) |
| `NotRelocatable.nested` | a list or another scroller is inside the scroller, or an element that is not in a root pushed a content mask inside it (an `overflow` clip, a radius, a transform, `Window::scroll_patch_note_clip`): what is under that clip was recorded under the mask of the scroller where the clip covers all of it, and a translate would draw it past the edge that cuts it. A clip inside a root's recording does not count: the root is replayed under the mask around it |
| `NotRelocatable.layered` | the scroller's children are painted in a stacking context of its own or in an order of its own, or hold a sticky or escaping box **that is no root of the scroller** (a sticky box that is a root is [built or moved by the translate](#a-sticky-box-in-a-div-scroller-is-a-root-the-translate-builds-where-it-is-stuck-slice-s2)) |
| `NotRelocatable.noRun` | none of the content is a root |

- **A culled root that comes into reach is built where it is.** A root that culling left out is a run with an empty recording, and a translate that puts it where culling would
  keep it builds it again at the box it has in the layout, as a row of a list that is built again is, instead of holding the frame (`runsRebuilt` counts them, and they are
  not `rowsBuilt`). The window asks the embedder for the element of the root by its id (`Window::set_scroll_patch_builder`, a `ScrollPatchBuilder`, installed with the scroll
  gate, before the first frame). When a scroll is classified, `knows(id)` says whether the embedder has an element for a culled root that would come into reach; if it does not,
  the root is `NotRelocatable.entered` as before and nothing is attempted, so an id the embedder cannot build costs no declined build. `retain/scroll_roots.rs` answers from
  `Plan::scroll_roots`, which the frame built whole fills with each root in a `div` scroller it recorded to be put elsewhere, whichever box holds it (`retained_root` for one
  it skipped, `recorded_root` for one it built): the token of the recording, how the root was marked (relocatable, cull outset, `lift_z`, patchable), and the `FrameEnv` that builds
  its subtree again. The element is the one `retained_root` hands gpui, built from the tree as it is, under the place the root has among its siblings now. The window lays it out
  onto the node the root has and declines the translate when the build asks for another (`Height`), builds it as a whole frame does (not replayed from the culled recording),
  and splices its operations in the place of the empty run (`Splice` when the place cannot be found). The surroundings a root is built in (the element ids above it, the offset,
  the clip, the hitbox parent) are captured at every root, culled or not (zed `elements/div.rs`, `prepaint_unlifted_child`, and where its box paints its children),
  once per box that holds roots, kept with the run (`DivFrame::places`, kept for a root that was built again too), and only while a builder is installed. The root can be in any box of the scroller (the messages
  of a chat are in one column). The code is zed `window/scroll_patch/rebuild.rs`. A child that is no relocatable root, an id the builder does not know, or a page without a builder
  is `NotRelocatable.entered`. The same build serves a root that is not culled whose recording runs out: when a scroll puts it where its region does not cover the clip
  (`Region.top`, `.bottom`, `.side`) or under a clip that differs (`Clip`), the translate builds it again where it is (and records it around where it is now) when the builder knows
  it, as the list does for a row, and holds the frame as before when it does not; a culled root that stays apart is not built for that. Nor is a root that the shift
  puts where culling would leave it out: the scroller keeps what culling measured every kept root against (its box and what is painted below it, with the outset, `Reaches` in
  zed `scroll_patch/div.rs`, made by the same function as the cull test), and a root whose recording runs out where those are both clear of the clip is moved as it is, and its
  clipped-away operations are what a frame built whole leaves of it (a root that culling reaches later is replayed from a recording it fits: culling does not turn a recording
  into an empty one, only a build under culling does). It is built when it meets the clip. `runsRebuilt` counts every root built again, `runsUncovered` those among them whose
  recording ran out (the rest were culled roots coming into reach), and `runsApart` the roots a scroll left as they were by this rule, once per root and frame.

- **A sticky box is a root the translate builds where it is stuck, or moves.** See [the section below](#a-sticky-box-in-a-div-scroller-is-a-root-the-translate-builds-where-it-is-stuck-slice-s2).
- **Roots with differing z-indexes decline.** Roots that differ in `z-index` and are lifted into a stacking context outside the scroller are painted where that
  context paints them, ordered by it, so what a run left in the frame is not the recording's operations placed one after the other. The classifier calls such a frame
  eligible and the apply declines it as `Operations` at every tick (`applyDeclines`), so the frame is built whole. Not a cause of `held`; known, and not changed.
- **A `Region` miss of a root that is clipped away is not a miss.** A root a scroller keeps mounted far beyond the clip (TanStack's overscan) can
  travel more than its region (the clip grown by the overscan of its recording) before its owner takes it out, and by then it is hidden. `div_verdict`
  puts such a root as it puts the roots that stay clipped away (its operations are left as the frame holds them, `write_scroll_moves`; the hitboxes
  move) when the root is clipped away where it is and where it goes (`ScrollRun::is_clipped_away_at`, the test the write uses), the clips of its recording
  still fit there, and its reach (`ScrollRun::reach`: its box and painted extent grown by the outset its owner vouches for, `Window::painted_reach`, taken
  when the root is prepainted, which also holds what its recording left out: culled boxes and glyphs beyond the region and a font) moved by the shift
  stays clear of the clip and the clip it paints under, each grown by a pixel. A root with no known reach (no `cull_outset`, an extent that escapes or is
  placed by a containing block above it) stays a `Region` miss. The reach's outset is `Retained::reach_outset`, or `cull_outset` when that is unset. Ghia
  sets it from the `painted` ink of the subtree (`Subtree::painted_outset`, `layout/cull.rs`, wired in `renderer.rs` where the retained root is built):
  how far the subtree draws past its boxes where layout puts them. Unlike the `cull_outset` ink it ignores the absolute-position rule (a row placed by
  `top`, as TanStack places one, draws where layout puts it, so its reach is bounded) and is `None` only for `fixed`, `sticky`, what `block()`s the
  subtree, a box that escapes a clip inside the subtree (a static box that clips either axis holds an `absolute` box whose containing block is above
  it, which the reach does not measure) and a state variant that changes `position` (the element is then taken for an escape, and not for the
  containing block of one) ([retention.md](retention.md#culling-clipped-content-38)). It is used to accept a move, never to cull. A build of the frame does not cull such a root either (the outset of its owner reaches
  the overscan of the scroller), it paints it clipped away; the hitboxes differ from that build only in the content mask of a hitbox the mask cuts away
  entirely, which the retention verifier does not compare (`Hitbox::is_reachable`). Counted by nothing: the misses it removes are the `Region.top`
  and `Region.bottom` that no longer hold.
- **The translate** writes the runs as a list's, then the quads and shadows no root holds (`Window::loose_operations` finds them while the frame is classified; the
  translate moves their bounds by the shift in place and leaves the mask, which is the scroller's clip, where it is: what the frame built at the new offset paints, in the
  same place in the order; they are told to the damage ledger as the runs' operations are, before and after, so the pixel copy of the scroller sees where they went. One that
  was clipped away before is moved too, as one that comes in is painted), the hitboxes no root holds (`Hitbox::scrolled_by`: the box moved, the clip around it stays), the
  scroller's `ScrollAnchoring` as its prepaint would leave it (`note_scrolled_in_place`: the anchor is dropped, the offset is the one the last step
  left, and the next layout picks another), the thumbs, the owner's moved-roots callback (`set_scroll_patch_moved`, which moves what the roots wrote into the
  registries once for all of them), and tells the owner of the scroller (`InteractiveElement::on_scroll_translated(shift)`): Ghia's moves the boxes the build wrote for the
  elements between the scroller and the roots (`automation::shift_built`; a box a root's tape holds moves with the root). The `scroll` event of
  `onScroll` is not the translate's: it is reported from the offset by the frame steps ahead of the draw (`frame_steps.rs`), the same for a built frame.
  The owner says whether it can be told before anything is written (`on_scroll_translated(ready, ..)`): Ghia's can when the tree is not locked by an update, and
  a translate that finds it cannot is declined (`applyDeclines.Window`) and the frame is built whole.
- **The gate.** gpui gives the gate the key of the scroller the frame would be a move of (`Window::set_scroll_patch_gate`: the one scroller of the frame
  shown, a list or a `div`, that moved, `None` when it is not exactly one). The scroll of that scroller is not an `Edited` source (`Retain::sources_changed`
  leaves it out); the scroll of **any other** scroller is. gpui knows only the scrollers in `rendered_frame.scroll.divs` and the lists: a scroller inside a
  relocatable root or a row is recorded with it (`scroll_patch_begin_div` notes nothing while a relocation records) and no translate moves its content, so one that
  script moved (`scrollTop = n` from the `onScroll` of another scroller, instant, with no commit) would be left where the frame shown had it. Such a wheel step is a
  frame built whole, which shows it.
- **The thumb.** A scroller's bar notes its thumbs (`Window::paint_scroll_thumb(scroll_key, ..)`, one per axis, x then y, every frame whether the bar shows the thumb or not: the place among a scroller's thumbs is what names one) and is planned and moved as a list's; the
  fade of its thumb is still a built frame (`repaint_thumb` is a list's). A bar painted inside a recording (a scroller that is a retained root of its own, or one a
  non-Ghia owner records) notes nothing: the recording that holds it moves with its root and it is no scroller of the frame shown, so `plan_thumbs` has no thumb to hold the
  translate for (`Thumb.track`). A row that holds a scroller with `overflow: auto` is never recorded (`Exclusion::Scroller`); one with `overflow: hidden` is, and is recorded with its scroller.
- **After a translate the offsets are the frame shown's.** `Retain::seen.scrolls` is what the next frame or tick compares a scroller's
  offset with, and a frame that built nothing left it at the offset of the frame built whole, so the next tick (a hover that follows the
  scroll, a caret's blink) declined `Sourced` for a scroll the translate had drawn. The settled callback of the translate
  (`install_scroll_gate`) takes the offset of the scroller it moved as it is now (`Retain::note_scrolls_translated`, given the key of that scroller by gpui) and
  of no other: one that script moved in the meantime is moved for the next frame that builds. A wheel step is still a source of the tick
  its own `note_scroll_moved` asks for, since the offset moved after the frame shown.
- **What a root built in the frame hands to its own stacking context is the root's.** A row that comes into a scroller is built, and
  recorded in a region of its own: what it paints is painted into a scene that holds only it, so the operations are numbered there. A row
  with positioned boxes in it (TanStack's rows: absolute, moved by a `translateY`, with an avatar and a column of lines positioned in it) hands
  them to the stacking context the row forms, and `scroll_patch_note_lifted_child` took each for a child of the scroller that no root holds:
  the operations it painted were counted as `NotRelocatable.unrooted` against the numbers of the frame (75 to 82 of them, at positions 1 to
  145, where a recording has them and a frame of the stack app has the sidebar). A frame that built any row therefore was never a frame to
  translate from, and in the stack app that is the frame of every second tick. The scroller notes a lifted child only when no recording is
  open around it (`Window::is_recording_any_relocation`): inside one the root's run holds it.

Tests: zed `window/scroll_patch_div_tests.rs` (the translate is the frame built whole for the box that holds the rows, with a hitbox, rows in the flow,
rows with no hitbox and rows not culled, and for a background behind the rows, dividers of 1 px between them and a box with a z-index
(`a_box_that_paints_among_the_roots_moves_with_the_scroll`); each cause; the thumb; the verifier; the anchoring; the owner told), `scrollbar.rs`, `retain.rs`
(`a_frame_that_only_moves_the_rows_of_a_list_asks_for_the_sources_a_tick_asks_for`; `a_translate_notes_the_scroller_it_moved_and_not_another_so_the_next_frame_finds_the_other_moved`),
and react `scroll-patch-div.test.tsx` (every step a translate, pictures, boxes, hit points, clicks, `scroll` events and `scrollTop`, a culled child that comes
into reach, the scrollbar, the verifier). A scroller inside a row that script moved: zed `a_scroller_inside_a_root_is_no_scroller_of_the_frame_shown` (the gate
is given the key of the one scroller the wheel moved, and the scroller in the root is not noted as the frame shown's), and react `scroll-patch-div.test.tsx`
(`script moved a scroller inside a row`, written from the `scroll` event, which the gate holds as `Edited`, or between two steps, which the recording of the row holds as
`NotRelocatable.unmovable`) and `scroll-patch-translate.test.tsx` (the same for the rows of a list, five steps held as `Edited`).

### A sticky box in a `div` scroller is a root the translate builds where it is stuck (slice S2)

One `position: sticky` box in a scroller used to make every wheel tick a whole frame (the feed of `examples/solid/plain-scroll` with `FEED_FLAGS=sticky`: 0 of
720 ticks patched, `NotRelocatable.layered` and `.unrooted` on every tick). The box was no root (Ghia's `Exclusion::Sticky` propagated to the box and to every box
above it, so nothing recorded it and its operations were loose in the scroller), and gpui held the scroller `Layered` for any sticky box it placed.

- **Ghia records the sticky box as a root of the scroller** (`Retain::recording_as`): a box with `position: sticky` that is a child of a `div` scroller keeps its
  `Exclusion::Sticky` (nothing skips it, `Kept::Excluded`, and every box above it is still no root, since `Below::excluded` holds it), but is recorded as a root and
  registered in `Plan::scroll_roots` like any other (`retain/scroll_roots.rs`), so the builder knows it. Its key is the one of the frame (`unit_key`): no frame
  replays it from a recording, since where it is stuck is not in what the key says (the scrollport and the containing block, which moved). A sticky box inside a
  root is no root: the root holds a sticky box and is excluded as before (so is a patch root, `Exclusion::declared`), which keeps a hover or tick patch from
  replaying a stale stuck offset. The box is recorded whatever its size.
- **gpui counts where a sticky box is placed.** `Window::stickies_outside_roots` is the count of sticky boxes placed since the window was made less the ones that
  roots of a scroller placed while they were prepainted (`scroll_patch_end_root_prepaint`); a scroller that places one outside every root is still `Layered`.
  A recording held from being moved by that and by nothing else (`Recorded::sticky_only`) is a run a translate may put elsewhere, if it knows where the box is.
- **The rule** (`Window::div_verdict`, `sticky_run_moves_with_the_content`). Where a sticky box is stuck is not a distance from its recording, so each
  box notes how it was placed (`sticky::Placement`: where layout and scrolling put it, its insets, the scrollport and the containing block it was held
  to, noted when `Div` places it, `ScrollRun::stickies`, in the coordinates of the recording). A sticky run is **moved** by the shift as any root is (the other
  checks of a move, `Region` and `Clip`, apply) only when every box in it is moved as far at the offset the frame shown has as at the one the shift gives:
  the offset along an axis is a clamp that is monotone in how far the content moved, so a box moved as far at both ends is as far all the way between
  them, and it is then where the content has it (natural, below the clip, or pushed out by the end of its containing block, above it: pushed out, it is
  the same distance from its natural place however far it goes, which is no reason to build it every tick). A box that is stuck to the scrollport, or is
  being pushed out by its parent, is where the scroll puts it, whether the clip cuts it away or not: stuck at `top: -200px` or at the top of a scrollport
  that an ancestor's clip is narrower than, it is outside the clip and its bounds, hitboxes and the translation the owner is told are still what a build
  gives and a move does not. Such a run is **built where it is** (`runsRebuilt`) when the owner knows it and the scroller kept its surroundings, and holds
  the frame (`NotRelocatable.unmovable`) when not; so is a run that noted no placement (a root that was replayed). The scrollport of a box inside a
  scroller that is itself inside the root moves with the content (`Placement::inside_root_at`).
- **A root a stacking context holds is built again inside the lift** (`rebuild.rs`, `draw_lifted_run_again`): a sticky box is positioned, so the context holds it
  (`Retained::lift_z`). The scroller keeps the surroundings captured at the lifted root (`scroll_patch_note_lifted_child`, where `ScrollRun::around` is also
  made), the translate lays the root out onto the node it has, prepaints it in the lift it was prepainted in at the offset the scroll gives it, hands it to the
  context and paints it as `draw_entering` does, under a stand-in for the node the context paints from. The rectangles a sticky box is held to (`sticky::Frames`,
  the scrollport and the containing block) are part of the surroundings (`Surroundings`): the containing block moved with the content (`content_moved`). The splice
  takes the old root out and puts the new one in its place (`plan_lifted_root_replacement`, `plan_lifted_reinsertion`): the hitboxes of the old root are taken
  out by the splice that puts the new ones before the first of them, since a root that is replaced has no neighbor that is sure to stay. A build of such a root is
  no effect that declines the translate for the sticky box it places (`Effects::blockers_but_sticky`).
- **Painted after the flow.** A lifted root is painted after the roots in the flow, though it is prepainted among them, which the batch of splices did not know:
  a part that a context paints (`Splice::paint_apart`) is moved by what the splices in the flow made before it (`flow_painted`, applied to its places and to the
  runs that come in), and the parts a context paints are ordered by `z-index` (`Splice::lift_z`, set by the splices of a root that is lifted: its removal, its
  rebuild, the roots that come in beside it): a part is also moved by what the lifted splices of a lower `z-index` made before it (`lifted_painted`), which is
  not the order the splices are made in (last prepainted first); at one `z-index` the context paints in the order of the tree, which is the order they are
  made in. Where each recording says it paints is its place in the frame, not where it prepaints, whenever the frame has a root a context lifts: a recording
  tells whether it is after the part by the operations (`move_recordings`: a recording that begins at a part that paints nothing is told by its prepaint and
  by what it is, as before). A root after the scroller in the flow is painted before what the context lifts though it is prepainted after it, and a root the
  context lifts at another `z-index` is painted before or after the sticky roots at theirs; the prepaint order moved their places by the operations a sticky
  root built again gained or lost, and a hover patch of them then spliced the wrong range of the log. A root that a context lifts at a negative `z-index` is
  painted before the flow and is not ordered by this (no page of the fork has one). The operations of a root that the context paints after the roots around it
  are found by its id (`scroll_patch_end_root_paint`: the frame notes a root's operations where it is painted, which is later than the runs after it;
  `ScrollFrame::lifted_unpainted` says which run, so that a root that is no run does not look for one), a run in the flow with no operations where a lifted part
  is put is before it (`edit_runs`).
- **Damage.** The rebuilt root's old operations are in the scene when the shift is planned and are not moved ones, so the pixels they covered and where the copy
  puts them are drawn again (`ShiftPlan::residual`); the splice adds the operations that come in. The header at the top of the scroller is drawn, and what is
  around it is copied. (`ShiftPlan::new` gives the shift up when a root that culling left out is among the moves: it is painted under the empty mask, which is not
  the clip the pixels are copied inside, so a feed whose roots are culled does not shift.)
- **What a splice costs.** A splice of any root, however small, made the tab order again from the log (`TabStopMap::splice` rebuilds a sum tree of every tab stop of
  the page), which was 56% of a tick that built a two-element header (10.5M instructions a tick): a splice that takes no tab stop out and puts none in leaves the
  tab order as it is (`splice_one`). On the sticky feed of the plain-scroll page (`PAGE=feed FEED_FLAGS=sticky`, 720 ticks): 0 of 720 patched, mean 12.8M, worst 45.5M
  before; 719 of 720, mean 3.96M, median 3.27M, worst 24.3M (a first tick; in the steady state 14M: a card that comes in beside the header, or the 13 headers
  whose recordings run out of their region in one tick) after. The feed without a sticky header: mean 2.29M (2.28M), worst 16.1M (19.9M); chat of 500: 4.87M (4.78M), 23.9M (23.9M).
- **Counts.** `getPatchCounters().scrollPatch.runsRebuilt` counts a sticky box built again as it counts any root: a culled root that comes into reach, a sticky
  root that is stuck or pushed out where the scroll puts it, and a root whose recording ran out too (`runsUncovered` is the last of these). The perf gate scenario
  `scroll-feed-sticky` pins the decline reasons of the page (`held`, `applyDeclines`).
- **With no builder installed** (a window whose owner does not call `Window::set_scroll_patch_builder`) a sticky box in a root is no longer a layer of the
  scroller: a root whose boxes all move with the content is moved by the translate (the scroller was `Layered` for any sticky box it placed before), and one
  that holds a stuck box holds the frame as `Unmovable`, which is what any root that cannot be moved holds it as. A sticky box that is no root of the scroller is
  `Layered` as before. The surroundings that a patch unit and the rows of a list that is built again are captured in (`Surroundings`) now hold the rectangles a
  sticky box is held to (`sticky::Frames`: two optional rectangles and the number of scroll containers around), which is captured for every unit and every
  rebuild of a row whether or not the page has a sticky box.
- **What the scroller keeps per root.** The scroller keeps, while a builder is installed, the surroundings each root is built in (`DivFrame::captured`); the paint
  captures them once for the box that holds the roots, keyed by the node that box has open when its children begin to paint (the node open at a root is inside the
  root before it, so a key by that captured the surroundings of every root: 200 captures for the 100 roots of a page in the two passes of a frame built whole, 2
  now, `the_surroundings_of_the_roots_of_a_box_are_captured_once_for_the_box_in_a_frame_built_whole_...`). They keep no dispatch parent: the splice that builds a
  root says where its nodes hang (`EntryPoint`). A root that leaves is dropped from what the scroller keeps (`captured` and the culled children), and a culled
  root that leaves in the commit that would bring it into reach is taken out and not built. What culling measures below a child (its painted extent) is measured
  for the roots a scroller keeps and not for every child it tests. The builder (`ScrollPatchBuilder`) is given the id the root is kept under, the ids of the
  elements around it as well as its own.

Tests: zed `scroll_patch_div_tests.rs` (`a_wheel_through_sections_with_sticky_roots_is_a_translate_at_every_step_and_the_frame_built_whole`, also under the
verifier; `a_sticky_root_clear_of_the_clip_is_moved_with_the_content_and_not_built`; a sticky root with no builder holds as `Unmovable`; a sticky box that is no
root holds as `Layered`; `a_translate_that_builds_the_stuck_header_shifts_the_pixels_around_it`; `a_sticky_root_stuck_at_a_line_outside_the_clip_...` and
`..._at_a_scrollport_wider_than_the_clip_...`: `top: -200px`, and a scroller cut by a box around it, each against the frame built whole in the boxes of the
sticky roots; `the_recordings_after_translates_that_build_...` (a root after the scroller and a lifted one at `z-index: 2`, sticky roots built with other
operations by every wheel, one at `z-index` 3 and one at 1, two stuck together: what is at the place each recording says it paints at is what the frame built
whole has), `the_roots_after_the_scroller_are_hovered_as_the_frame_built_whole_is_...` (the hover patch of those after the wheels, also under the verifier),
`what_a_scroller_keeps_to_build_a_root_goes_when_the_root_leaves`), react `scroll-patch-div-sticky.test.tsx` (70 steps down and 70 up
across stuck, pushed and unstuck headers: every step a translate, the pictures, the boxes, the stuck header's `getBoundingClientRect` and the hits as with the
translate off, and the verifier's mismatches).

### The document is a `div` scroller (slice S3)

A page whose content is a child of `<body>`, with no scroller of its own, drew every wheel tick whole (`examples/solid/plain-scroll` with `DOCUMENT=1`, 150 cards: 0 of 240 translated, 1217 elements built a tick, 90 M instructions). Five things held it, and four are gone.

- **The root stacking context is an anonymous box around `<html>`** (`viewport::root_context`, wired in `GpuixView::render`; [scroll.md](scroll.md#the-viewport-scroller)). `<html>` was the one element built with a forced context, and gpui sets `reorders` on a scroller that is a stacking context (`elements/div.rs`, `reorders_children`), which holds its children `NotRelocatable.layered`. The context is now above `<html>`, which forms one only as its own style does (`viewport::roots_context` in `build_element_unpumped`: the flag that says an element is the root of a context is cleared for `<html>`, so retention records `<html>` as a context only when its own style makes one, as gpui builds it). The box has no host, no id, no hitbox and no accessibility node and is `size_full()`, so no layout changes; paint order is CSS's (the canvas, painted by the box itself, then the negative `z-index` boxes, the flow, then the lifted boxes of the context).
- **The document's `Scroller` is a `div` scroller's.** `unmovable()` and `Scroller::movable` are gone, so its children are recorded roots and are registered for the translate's builds (`retain/scroll_roots.rs`).
- **`<body>` is the spine and the cards are the roots.** The user agent style makes `<body>` 100% of the window, so it fit `Scroller::fits` and was one root holding the page. A box of a `div` scroller whose content reaches past it by more than two viewports is no root now ([retention.md](retention.md#roots-under-a-scroller-move-with-it)): every host element publishes how far its content reaches past its padding box (`ElementBounds::overflow_width`, `overflow_height`, from taffy's content size, zero on an axis the box clips, written in `painted` by `automation::content_overflow`). The rule counts the extent with the overflow, and not any overflow: a box whose content pokes out by a few pixels (text taller than its fixed box) is still a root, as it was, and the rule names no element.
- **A canvas of layers still declines.** A gradient or image on the root or the body is painted by the root context at the offset of the document, so a translate would leave it behind: `Canvas::has_layers` (set in `paint_canvas`) makes the owner decline (`scroll::on_translated`'s `ready`), counted as `applyDeclines.Window`, and the frame is built whole as before. The pin in `viewport-scroll.test.ts` ("a wheel step over a document with a canvas of layers") reads that decline where it read `NotRelocatable.layered`. A plain background colour is no layer.
- **`position: fixed` in the document is still an escape** and holds the translate as `Surroundings`, as in a `div` scroller. Follow-up.
- **Sticky works as in a `div` scroller** (slice S2): a sticky box that is a child of a spine box is a root of its own, built where it is stuck.
- **A loop that shows holds the translate, as it holds a `div` scroller's.** A keyframes animation with `infinite` iterations in the window makes the last frame ask for another (`Asked::other`), and the window's gate answers `Clock` to every wheel step, so each is built whole (`held.Clock`) in the document and in a `div` alike; the gate and the hold in gpui are the ones PR 96 has, so this is not new with the document being a scroller. A loop that is not in the window is dormant and holds nothing. Pinned by `scroll-patch-loop-hold.test.tsx`; a follow-up is to build the loop's root where it is, as a row with a running transition is.
- **The document is a scroller only once it has a box, and the roots are built again in the frame that changes that.** A `div` scroller before its first layout has the window for a box and records what it holds to be moved, as the frames after do; the document is declared to scroll whatever it holds (`<html>` is `auto`), so that rule recorded the roots of every page, one that never overflows included, to be moved by a scroller it never was, and a replay of such a root once the document stopped being one differed from a build (verifier mismatch: a positioned box lifted in the recording). The document's `Scroller` therefore starts with its first laid-out box (`handle.padding_box()`). A recording made while the document was no scroller and replayed once it is (or the other way round) is refused by gpui and built late without the handles of a root that moves (the verifier finds the replay lacking them), so the frame in which the document starts or stops being a scroller builds every root (`Retain::note_document_scroller`, `document_flipped`, `Kept::Everything`): once, when the page first overflows, instead of a whole frame at the first wheel.

Measured (release addon, `profile-plain-scroll`, `DOCUMENT=1`, 720 ticks, `A11Y=0`; mean, median and worst, in M instructions; the `div` page in brackets): feed 719 of 720 patched, 2.47, 2.02, 20.8 (2.28, 1.87, 15.8); sticky feed 719, 3.89, 3.31, 20.9 (3.87, 3.28, 18.5); chat of 500 719, 4.91, 4.02, 30.3 (4.87, 3.95, 25.5). Perf gate scenarios `scroll-doc-feed` and `scroll-doc-feed-sticky` pin the counts, `held` and `applyDeclines` included. The page of the document builds 1217 elements a tick when it is held (90 M instructions).

- **The wrapper is one more node a frame lays out, prepaints and paints** (`layout.nodesLaidOut` +1 at mount, `frameWork.painted` and `prepainted` +2 and `layout.nodesReused` +1 in a frame built whole), on every page.
- **A document that overflows is a scroller for retention in all it does**, so what a `div` scroller's content costs applies to it: roots are kept near the window up to the overscan (a hover in the cards within three windows of the visible one is painted and not culled), and a box that is bigger than two viewports (with what it holds past it) is the spine of the roots it holds (built, never recorded), unless it is a patch root or a box root, which stays where it is with no overscan. A root that holds a keyframes animation or a motion is recorded with no overscan, so the loop is culled at the clip and dormant offscreen ([retention.md](retention.md#roots-under-a-scroller-move-with-it)).
- **A box that holds a hover patch root and paints no layer of its own is the spine of it** (slice S3c). A box that fits is recorded to be moved, and gpui records no root inside a recording that is moved (`window/retained.rs`, "a relocation does not nest"), so a hover patch root in one was no unit and its hover was declined (`Hover:UnknownUnit`, `Box:UnknownUnit` for a box root): the box was rebuilt whole by a hover. In a document that overflows by less than two viewports that was `<body>` and the page around the sidebar, so a hover on a sidebar of 60 rows built 124 elements, where the rows were patch roots and 8 were built when the document was no scroller for retention; it was so in a `div` scroller as well. Now such a box is built and not recorded (`Retain::spine_of_hover_roots`, [retention.md](retention.md#roots-under-a-scroller-move-with-it)): the rows are the roots the scroller moves, a hover builds 8 elements again (`offscreen-animation-work`), and a wheel is a translate (`scroll-patch-hover-roots.test.tsx`, in the document and in a `div`). The boxes it makes the spine of are built by every frame, 2 elements more in a hover frame and up to 4 in an idle tick of that page. Only a box that pushes none of what holds the translate for a box that is no root can be one: no clip (`overflow` other than `visible` on an axis, `NotRelocatable.nested`), no lift into a stacking context and no context of its own (an effect, a transform, a position, a `z-index`, `content-visibility`: `NotRelocatable.layered`). A box that paints one stays a relocatable root, and the hovers of the rows inside it are declined as before; gpui would have to record a root inside a recording that is moved, or the clip would have to be a root of its own. Follow-up. A `overflow: hidden` box is a scroll container for gpui, so a translate of the scroller that holds it is held `NotRelocatable.nested` whatever is in it (not new).

Tests: react `scroll-patch-document.test.tsx` (70 steps down and 70 up through a long page, with and without sticky headers: every step a translate, the pictures, the boxes, `getBoundingClientRect` of the stuck header, the hits and `scrollY` as with the translate off, and the verifier's mismatches), native `viewport-scroll.test.ts` (the canvas pin), `retain.rs` unit tests for `Scroller::fits`. Slice S3c: react `scroll-patch-hover-roots.test.tsx` (40 hover rows in a plain box in an overflowing document and in a `div` scroller: each hover a patch of 14 elements or fewer, every wheel a translate; the same box with `overflow: clip` and a radius: every wheel a translate, the hovers declined, pinned as the follow-up above; the verifier's mismatches), `retain.rs` `a_box_of_a_scroller_that_holds_a_hover_patch_root_is_its_spine_unless_it_paints_a_layer_of_its_own`.

### What kept the stack app's ticks whole (slice D1b)

D1a left the stack app at 0 translates of 720. Three things held it, and one of them is not the wheel's.

1. **The hover followed the commit, not the wheel.** A wheel over a `div` did not follow the hover (`follows_build` is `no` for a frame whose only
   cause is the scroll offset, as for a list), and the translates leave it where it was. What followed it was the frame after a **batch tick**:
   TanStack's commit for the rows the offset needs changes the tree, and a frame that changed the page followed the hover at the next frame. In the
   stack app 356 ticks of 720 carry a batch, and every one of the 299 ticks whose pointer chain changed came right after one (272 of them carry no
   batch of their own). A list had the same rule (the 51 `Edited` of the plain mailbox are its commits and the hover tick after each) and fewer
   commits. That tick was a hover that paints with a wheel step in it: the hover patch declines `Relocated` (`Placement::Deferred`: TanStack's rows
   are lifted, the patch paints a lifted root in its region only when it is put where it was recorded, and the roots a translate moved are not), so
   the frame was built whole.
   **Decided (coordinator, option a): while a wheel is in flight a build that changed the page does not make the hover follow** (`HoverAfterScroll::after_build`
   ignores `build_changed` while the wheel's deadline is pending); it follows when the wheel is quiet. Lists and divs alike, as Chrome holds the hover
   during a scroll. Every ordinary tick of the stack app is then a translate (362 of 720); what is left is the 356 batch ticks (D2).
2. **`Retain::seen.scrolls`** is the offsets of the frame shown after a translate (above).
3. **`NotRelocatable.unrooted`** (above).

**Measured** (`PHASE=scroll APP=stack A11Y=0`, release addon, test renderer, ghia-bench's data; per tick instructions are `input + clock + drawFrame`):

| | translated | mean | median | no batch ticks: median | batch ticks: median |
|---|---|---|---|---|---|
| D1a (`cba5569a`) | 0 of 720 | 12.22M | 10.34M | 10.20M | 13.46M |
| + `seen.scrolls` after a translate | 0 of 720 | 12.23M | 10.36M | 10.20M | 13.38M |
| + the lifted children of a root are the root's | 92 of 720 (the no-batch ticks that do not follow a commit) | 11.97M | 10.28M | 10.19M | 13.42M |
| + the hover held while a wheel is in flight | 362 of 720 (every no-batch tick) | 10.62M to 10.73M | 9.53M | 6.12M | 13.66M to 14.03M |

A translated tick costs 6.3M to 6.4M in the stack app (the list's is 3.5M to 5M; the roots are ~24 rows of 140 operations each, and a div
scroller's translate also moves what the box that holds them has). The first reason for the others is `Edited` for every one (the batch,
or the hover that follows it); the declines of the apply (`applyDeclines`) and `mispredicted` are 0.

**The end of the scroll.** The hover follows once the wheel is quiet. For rows in a `div` scroller that are not lifted (in the flow) that frame is a patch of the
two rows now: the patch of a root that a translate moved compares its tape with the recorded one moved by how far the translate moved it
(`moved_row`), for a root in a `div` scroller as for a list's row. For lifted rows (TanStack's, absolute) it is
still a frame built whole after a `Relocated` decline of the hover patch, which is the engine's (`region` of `prepare_unit` needs `Placement::InPlace`) and costs one
frame per scroll. For a list the follow at the end of a scroll whose rows left the frame (the row the hover was on is no longer built) is a patch of the row it enters
when the commit's frames were drawn before the wheel went quiet, as `scroll-patch-hover.test.tsx` asserts (the commit's frame is the one built whole, the follow one patch and no
frame built whole). A follow that finds the commit's view still queued at the end of the wheel (`PendingView`) is built whole: it is the case of a clock advanced before the commit's frames were drawn.

Tests: zed `scroll_patch_div_tests.rs` (`what_a_root_built_in_the_frame_hands_to_a_context_of_its_own_is_the_roots`: the roots rebuilt in the
frame shown, then a translate that is the frame built whole), `retain.rs` (`a_scroller_whose_content_a_frame_moved_in_place_is_where_the_next_frame_finds_it`),
react `scroll-patch-div.test.tsx` (rows with a hover colour and a pointer that stays through wheel steps that cross row borders, the hover at the end
of the scroll (a patch for rows in the flow), commits with every wheel step that leave the hover and its `pointerenter` and `pointerleave` until the wheel is quiet, a tick after
translates, rows that come in with a wheel step, plain and under the verifier), `hover-after-scroll.test.tsx` (a commit or a transition while a wheel runs, in a list and a
scroller), `hover_after_scroll.rs`. The two react cases that
concern the two fixes pass with the fixes taken out: only the stack app discriminates them, as the table above does.

### Roots that leave and come into a `div` scroller (slices D2a and D2b)

TanStack's scroll handler commits the rows the new offset needs: rows that enter the window are created, rows that left it are detached and destroyed. A commit that **only takes
children out of a `div` scroller's content, or puts new ones in it** is drawn as the translate with those roots taken out of the frame and the new ones built in a scratch frame and put beside the root
that stays next to them, so the tick builds no more than the children that came in, as the rows that come in and leave a list do ([slice G3](#rows-that-come-in-and-leave-slice-g3)). A commit that
also changes another element, takes out or puts in a child the rules below do not cover, is `Edited` and a frame built whole, as before. In the stack app 66 of the 356 batch ticks are removals only, 76
additions only and 224 both.

- **The commit rule** (`RetainedTree::mark_removed`, `mark_added`, `pure_membership_since`). `detach_child`, and `destroy_element` of an element that is in the tree, are a *removal* when the
  child is out of flow (`position: absolute` or `fixed`: nothing after it is moved by its leaving), nothing in it can take focus, its parent is in the document, has no generated
  content, and no anchor or box root follows it (the patch that follows an anchor is the better frame). `append_child` and `insert_before` of an element that was never in the tree are an *addition*
  when the parent is in the document, generates no content, is positioned (it places the absolute children it has), no anchor follows it, and a frame found absolute children of it inside a `div` scroller's content
  (`note_scroll_content_parent`, noted with the entry start; a parent outside every scroller keeps no list, so appending thousands of nodes to it costs nothing more). A parent that is a scroller itself (a `position: relative; overflow: auto` box that holds the roots) is none of this, for additions and for removals alike (`GpuixView::is_scroll_container`, read by the gate): its box does not move with its scroll, so the origin a root comes in at would miss the offset, and a root that leaves may be what its scrollable overflow reaches to. The lists keep a set of the children beside them, so that
  every test is one lookup. A framework gives the new element its style and its
  children after it has put it in the tree, so what it is is judged when the frame asks, and what is done to it until then (`in_a_new_child`) is part of the addition: it is not a change of the frame
  shown. The revision such a change takes is not `other_revision`, the revision of the last change that is not one: `pure_membership_since(shown revision)` is the list of removals and additions
  when `other_revision` is not past the revision the frame shown was built at and every child that came in is, by then, `position: absolute` and placed by its parent, nothing in its subtree can
  take focus, load, run a motion or start a transition (`addition_leaves_the_rest`), and `None` for any other change. A child put in and taken out before a frame draws is in no frame. `take_structure`
  hands the lists over with the other changes. A pure membership change outside every anchor is `Dirty::Layout` and not `LayoutPatchable`: no tick asks for it (a tick holds the translate as `Clock`), and
  the view is notified as a commit notifies it, which the translate takes off the queue as it does for the scroll. Creating an element takes no `other_revision`: putting it in is the change.
- **The gate** (`Window::set_scroll_patch_removals`, `retain/scroll_gate.rs`). The gate says `Edited` for the commit as for any other, so a list's translate is never one that took
  rows out. The classifier of a `div` scroller's frame asks the owner again, when the gate said `Edited`, whether it was only removals and additions: the owner runs the rest of its gate as if
  it were not an edit (animation, clock, the sources, the bar) and says which roots left and which groups came in (`ScrollRemovals`, by the id each retained root was built with). Ghia also asks for
  what a frame that keeps the rest where it is needs: the box of each child that left is inside its parent's (the scrollable overflow does not shrink), every child the parent keeps is
  a root with a tape (what a root nested in the page wrote is found by its tape), and the roots that leave are not inside a paragraph. Every id has to be a run of the scroller (a
  child that is no root, or one in another scroller, is `Edited`), else the frame is built whole.
- **What comes in** (`retain/entering.rs`, `ScrollEntering`). The children that came in under one parent and follow one another in the tree are a group, beside the root that stays next to it in the
  tree (the one before the group, or the one after it for a group at the start): a root of the scroller that a stacking context holds (`ScrollRun::lifted`), with a hitbox, that has not left. Where each
  is put and how big it comes out is worked out from its style and the box of its parent in the frame shown, without laying the parent out again: every child of the parent is absolute (so its index
  among its siblings is its place in the document), the parent is not transformed, and the child names its `top` (and `left`, or, for a child that is block-level, takes the place where the content of a parent that is a block (`display: block`, or none on a `div`, `p`, heading or list element) that runs left to right begins; a parent whose direction cannot be read declines),
  its `width` and its `height` in px or %, with no margin, bound on the size, ratio or other inset, and its box lies inside the padding box of the parent (the scrollable overflow does not grow); a translation by px or % moves the box, and the moved box lies inside
  the padding box too, and any other transform is a layout of its own. The neighbor has the z-index the children have (`ScrollEntered::lift_z`, 0 for `auto`), since the roots of the group are handed to the context the neighbor is
  handed to; a child that is a run of the scroller already is not one that came in. Anything else is a layout of what holds the child, and the frame is built whole.
- **Building them** (zed `Window::build_enter_group`, `Window::draw_entering`). Each child is built by `GpuixView::build_entering` as the frame that built its siblings built it: from the `BuildStart`
  `Retain::note_entry_start` noted for the parent (the children of an element that has absolute children inside a `div` scroller; one clone for each parent in a frame) and the shape of the parent,
  entered the way a list's row is (`Retain::begin_entering`, no part of the page's decision, no row of a list to sweep). zed enters the surroundings the neighbor was prepainted in
  (`ScrollRun::around`, noted by every lifted root of a `div` scroller), lays each child out as a root of its own in the width of the parent's padding box (declined as `Height` when it comes out
  other than the size said), prepaints it at its origin plus the scroll's shift, hands it to the stacking context as the scroller does (`begin_lift`, `finish_lift`, `end_stacking_context`), and paints it
  with the context's own `paint_lifted`, which brackets its operations with the content mask the context uses. A child that registers tab stops, that a patch cannot take, or that is not a root a
  scroll can move (`is_scroll_movable`) declines as `Row` or `Splice`. Nothing of the frame shown is written until every group is built. The roots a patch repaints (a hover style) keep the units they
  register, hung off their parent's node.
- **Putting them in** (zed `Window::plan_root_entry`, `plan_lifted_insertion`, `Splice::lifted_hitboxes`, `RunEdit::by_position`). The place is the neighbor's part of the frame, from its recording: before its
  first dispatch node (the wrapper of the root) and its operations' opening mark, or after its own recording and its closing mark. The hitboxes of what the context holds are in the order of the
  context's paint and the part of the frame that a recording says is not where the context put them, so they are put next to the neighbor's first or last hitbox by id, wherever it is when the splice is
  made. The recordings and the runs that come after the point move by it, told apart by the dispatch nodes (`SideCut::witness`), the one vector that is in the order of the tree for roots a
  context holds. A group that comes in where a root that leaves ends or begins is put in the order the splices are made in (last first, a tie by the order of the batch). The roots that leave are taken out as before.
- **Ghia's part** (`TapeStore::note_membership`, `settle_rows`, `settle_membership`). The roots that left are taken out of the registries as a list's rows are (their tapes, boxes, text and start
  regions) and out of the page's records (`forget_left_rows`), before the sweeps and before a frame builds. What the roots that stay wrote of text carries the path the root has in the document, the child
  indices from the root: each is put under the index it has among its siblings now (`DocPath::moved_sibling`) as a replay of it is (`text::renumber`: the tape's writes in the text registry, the one registry whose writes hold a path (`write_placed`); the start regions, painted text and paragraphs of the root are what they were and are not taken out and put back) and its tape keeps the path.
  What the roots that came in wrote is at the end of the registries and goes where the tree has it (`order_by_rows` over the roots of the parent in the order of the tree). The row of each list that wrote is found by walking up the lists it was nested in until one is the root of a row (`RowIndex`, made once for the registries), and a registry whose rows are one block in the order of the rows already is left as it is: the rows of a scroll that brings a row in at the end of the siblings, with nothing written after them, cost a pass over the owners and no move. Only a registry whose rows are apart or out of order is rebuilt. The gate only plans it: `note_membership` keeps the plan, and `settle_adopted` (the settled callback of a translate, or the registries callback of the verifier's translate) settles it; every other settling
  (`settle_rows`, which the classification of the next frame and the build of a frame whole start with) forgets it, so a translate that gpui declined leaves the registries as the frame built whole has them. When the translate is
  settled the frame shown is the frame of the revision (`note_membership_drawn`: the changes are taken, what came in is no longer fresh, and `note_patched`); the entry starts of parents the tree destroyed go with the next `Retain::prune`.
- **The layout engine** (`TaffyLayoutEngine::note_entered_origin`, `mark_computed_unplaced`, `lay_out_entered_roots_of_scrollers_that_moved`, `last_computed`). The roots were laid out as roots, so their nodes hold the boxes of a layout of their own and not the page's: a scroller that picks its scroll anchor
  before the layout that puts them in the page would take them for a node at the top of the parent. A frame built whole picks from the layout of the frame before it, and its anchor stands at the next frame while the scroller is where that frame left it, so the pick of a frame after translates has to give the
  answer that frame did: the roots that were put in before the scroller last moved are candidates at the place that layout had them, and the roots put in since are not (the frame that moved the scroller did not have them).
  `draw_entering` records where a layout of the page puts each root that scrolls with the content (its box in the frame shown, less how far the window is from layout around the content of the scroller: `DivFrame::outer` and `phase` with the offset the frame shown has, which a translate keeps up to date),
  which is the origin the containing block's box and the `top`/`left` the translate used to place it give; the root's size is the one it was laid out at (the translate declines otherwise), and a transform does not move a layout box. A root so recorded is `Unplaced::Fresh`, with the offset cell of its scroller and the offset the translate left it at, until that scroller is somewhere else: a translate of it begins (`apply_scroll_patch`) or a pick begins (`begin_picking`) and finds the offset differs (a wheel built whole, a script `scrollTo`, a translate), and the root is `At`. A translate of another scroller moves no root of this one. A pick (`begin_picking`, around `pick_scroll_anchors` and `pick_anchors_of`) reads a root that is `At` from the recorded origin in `layout_bounds`, and what is below it from there; a `Fresh` root, and the nodes of a scratch layout that have no record, are `hidden` for the pick. A pick reads nothing but the layout before it, so the cached boxes and origins are all dropped when the pick begins
  (they are refilled from the layout, the seeds and the recorded places, and dropped again when it ends); walking the subtree of every `At` root to drop only those cost 2.2M instructions a translate once the marks had piled up. The mark is gone for the nodes a pass of the page computes (`place_below`) and when a frame ends (`end_pass_of_page`); the end of a scratch pass keeps it, as does a patch's pass (a hover between a translate and the next frame).
  A patch that would lay the page out again (`Window::lay_out_again`) while a root waits is declined `NotContained` before it lays out: its tree has none of those roots, and its layout would replace the boxes the pick reads (a decline leaves its layout to the frame built whole); the frame built whole then picks and lays out. Tests: `scroll_patch_div_tests.rs`
  (`an_edit_after_translates_that_put_every_visible_root_in_anchors_the_scroller_as_the_frame_built_whole_does`: translates down, and down then up so that roots come in at the top, then an edit that grows a box above, puts the roots down, puts the first one alone down, or grows the border above them, each against the frame built whole in offset and picture;
  `a_scroller_that_moved_in_a_frame_built_whole_picks_the_roots_translates_put_in_as_the_frame_built_whole_does`: a translate that puts every visible root in, then a wheel built whole or a script scroll, then the edit;
  `a_patch_that_lays_the_page_out_again_while_the_roots_translates_put_in_wait_...`), `taffy.rs` (`engine_lifetime::a_root_a_translate_put_in_is_read_from_the_place_recorded_for_it_once_its_scroller_moves`: `Fresh`, `At` and `Unknown` in a pick, `layout_bounds` reading the recorded origin and the boxes below it only while picking, `begin_picking` dropping the cached boxes;
  `the_move_of_a_scroller_places_the_roots_recorded_with_it_and_no_other`: two scrollers, one moves, only its roots are `At`).
  A root is prepainted at its origin as a row of a list is (`with_fractional_element_origin`): it is painted on the device pixel the origin rounds to, and reports its box and snaps its edges from the origin itself, so the box a root that came in reports (`getBoundingClientRect`) keeps the fraction the frame built whole gives it (it was rounded to a pixel before, which rows of 16.8px showed). Test: `scroll-patch-div-membership.test.tsx` (`is a translate whose rows come in where the layout of the page puts them`: rows of 16.8px, 16.75px and 17.3px, a percentage `top`, at scales 1, 2 and 4).
  Where a root comes in is read from the layout of its parent, not worked out from boxes automation reports: `retain/entering.rs` hands gpui the parent's layout node (`HostBox`, the node its last paint noted) and the `top` and `left` the style names (px or a fraction; `auto` left), as `ScrollEnteredOrigin::InHolder`, and `Window::absolute_area_of` gives it the area the layout holds the parent's absolute children in, which the size checks and a percentage use. gpui places the child as taffy does for a frame built whole (`TaffyLayoutEngine::absolute_child_origin`): the parent's origin in the page, summed down as `layout_bounds` does from the place of the scroller (its layout node and the origin of its box in the page, which the frame shown recorded in the `DivFrame` beside the distance from layout to window they are of one layout with) or from the origin recorded for a root a translate put in on the way up; plus `fl(top + margin.top) + (border.top + gutter.top)` with the parent's own border and gutter from its taffy layout and the `top` resolved by taffy's own conversion (truncated to a layout unit, a percentage against that area), the static position for an `auto` left; then the layout origin over the scale plus the window's distance from layout. Everything is single precision in the coordinates of the page, so past 2^16 px (a list scrolled to row 20000, where the ulp of a `top` is 1/32) `getBoundingClientRect`, the recorded anchor origin and the painted edge are the frame built whole's bit for bit, wherever the parent is on the page. A scroller inside a row of a list works: its place is recorded from the layout of the frame shown, seed included, and the chain starts there. What has no place is a chain that reaches neither the scroller nor a root a translate put in (a parent inside a row of a list inside the scroller, whose root's seed a pass drops; a parent laid out as a root of its own by a fallback, or one `detach_for_relayout` made a root), or a chain with a dirty node: the translate declines, and no origin is guessed from a default seed. The area the child is laid out against is read from the layout of the parent in device pixels, not through logical ones, and a child is laid out in the logical width that multiplies back to that area exactly; where none does (neither the quotient nor its neighbors in single precision) the translate declines, as the width of a layout that is not the page's is not guessed. Only a parent that is a block whose inline axis runs from the left has this worked out (a flex or grid parent falls back: taffy places its absolute children by other sums, and a right-to-left block puts them at the other end): any other, or one whose layout is not the page's, is a frame built whole; so is a `calc` length. A row that re-enters while its layout node is still a child of the parent falls back too: building it detaches the node, which dirties the parent. Tests: `scroll-patch-div-membership.test.tsx` (rows of 16.8px below row 20000 at scales 1 and 2, and from row 7800, which crosses 2^17 px, below a header of a fractional height; rows that come in, are moved by the translates after them, then a frame built whole, with the verifier on), zed `taffy.rs` `entered_origin_tests` (the child against `absolute_outer_origin` of a child laid out by taffy in a whole pass, from the root, the wrapper, a block between and the parent as scroller, over fractional headers, tops, borders (0.3 and 0.7 px) and scales, a parent just below 2^17, 2^18 and 2^19 device px, a percentage `top`, a parent that came in compared with a whole pass, the chains and parents it declines: dirty, detached by `detach_for_relayout`, a seeded root that is not the scroller (a scroller below a seeded root works and sums the seed), below an unknown root, flex and right-to-left); `scroll_patch_div_tests.rs` (`a_child_in_a_holder_is_laid_out_in_the_area_of_the_holder_to_the_bit`: a percentage width at scale 1.5 over a fractional area, as wide as in a whole pass; `a_child_in_a_holder_whose_area_no_width_multiplies_back_to_declines`, at 1.7).
- **Edges the pick of an anchor after translates does not close.** Both are pick differences, not wrong pictures: the frame built whole and the translated one may anchor a scroller to another box, and so scroll differently when the next commit moves what is above them.
  - A scroller B inside a scroller A, B partly in view, with roots a translate of B put in that are still `Fresh` (B has not moved since). When A moves and picks, its walk reaches B's content, finds those roots `hidden` and takes none of them as a candidate, where the frame built whole had them in the layout of the frame before it; A anchors to a box after them, or to none.
  - A translate lays nothing out, so it does not run the step of a scroller's anchoring that follows a layout (`ScrollAnchoring::after_layout`), and an anchor that a frame built whole would have dropped there because its box moved without a scroll is not dropped by the translate: it stands until the next frame that lays out, which drops it (or compensates) with the roots as they are then. A commit that is only membership moves no box that is there, so this is reached by a root that a translate put in being the anchor and a later frame built whole moving it without a scroll; the offset after that frame is the one the frame built whole gives from that anchor, which can differ from the one a page built whole all along would give.
- **What is kept per parent** (`Retain::entry_start`, `RetainedTree::scroll_content_parents`). A build of an element forgets both for it before it builds its children, and the first child that is absolute, placed by it
  and in a `div` scroller notes them again, so a parent that is no longer in a scroller or no longer has such a child is found out by its next build. A parent that is taken out of the tree or put under another one
  is dropped by `detach_child`, `append_child` and `insert_before`, and a new child of it is a change of its parent until a frame notes it again.
- **What stays whole.** Rows in the flow (what is after a row that leaves moves; the scroll extent of a scroller that holds them shrinks), a child with focusable content, a
  removal under an anchor, a box that is not inside its parent's, a child that comes in with no `top`, no definite size, a margin or a bound on its size, one that has a transition, a motion, an
  image, an input or any element but a block of text, a spacer whose size changes with the commit (it is another element changed), a neighbor with no hitbox, and the accessibility tree being
  on. Under the verifier the frame built whole after the translate is compared with it, registries included.

**Measured** (`PHASE=scroll APP=stack A11Y=0`, release addon, test renderer, ghia-bench's data, three runs after the review fixes): translated 707 of 720 (420 after D2a, 362 before), 349 of them membership translates (283 rows built,
288 removed), mean 9.01M, 9.10M and 9.13M a tick (10.1M after D2a), median 6.05M and 6.02M (6.31M). The 356 ticks that apply a mutation batch have median 10.90M and 11.06M and mean 12.68M and 12.77M (they were drawn whole, at about 13.8M); the 364
ticks that do not have median 4.74M. A membership translate costs a median 10.58M against 4.95M for the translates that move what is there, the rest being the build of the rows that came in. The review fixes changed no count; after the roots a translate put in were recorded for the pick of the anchor, three runs: 707 of 720 translated, the same 349 membership translates (283 rows built, 288 removed), mean 9.11M, 9.13M and 9.13M, membership median 10.36M, 10.70M and 10.75M. After the review fixes of round 4 (the roots painted from their own origin, a parent that is a scroller declined), three runs: 707 of 720, the same 349 membership translates, mean 9.06M, 9.08M and 9.01M, membership median 10.57M, 10.64M and 10.54M. After the roots were placed from the layout of their parent, as taffy does, three runs: 707 of 720, the same 349 membership translates (283 rows built, 288 removed), mean 9.18M, 9.03M and 9.10M, membership median 10.60M, 10.58M and 10.57M.

Tests: zed `scroll_patch_div_tests.rs` (`roots_that_a_commit_took_out_are_taken_out_by_the_translate`: absolute rows with each variant of the page, in the clip, in the overscan, with the pointer
over a root that left; `roots_in_the_flow_that_a_commit_took_out_at_the_end_...`; `roots_that_a_commit_put_in_are_put_in_by_the_translate`, `roots_that_come_in_are_put_in_as_the_frame_built_whole_has_them`
(before, after, between, beside roots that leave, in each variant of the page), `a_commit_that_put_roots_in_is_checked_against_the_frame_built_whole_after_it`, `what_is_under_the_pointer_in_a_root_that_came_in_is_hit`;
the verifier; a root that is no run of the scroller is `Edited`), `scroll_patch/div.rs` (`moved_over`), `retained_tree.rs` (the removal and the addition rules, `Dirty::Layout`), `text/selection.rs`
(`moved_sibling`), react `scroll-patch-div-membership.test.tsx` (absolute and transform rows, the pictures, boxes and `getBoundingClientRect` of the rows, hit points, clicks and the text selected across rows that came in, the hover over rows that came
in and over one that left, rows in the flow, a row with no height, with focus, a spacer that grows and a commit that also restyles stay whole, plain and under the verifier).

### A row of a list that runs a colour transition

A row of a `<virtual-list>` that holds a colour transition (a `:hover` that paints under Tailwind's `transition-colors`) is a patch root that the
frame built whole records while the run goes on, and the hover that starts the run is a patch frame, as are the ticks of the run. A wheel
step while it goes on is a translate that builds the row again at its new place, at the instant of the draw, where it used to be a frame
built whole (the clock gate held every translate while anything ran, and a patch root in a scroller could not be recorded or patched while a
run was in it). Three parts:

- **The row is built again by the translate, not moved.** The recording of a running row is of the paint of the instant it was recorded at, which a move would show at the new
  place. `Retain::running_rows` names the rows that hold what runs when all of it is a transition that only paints (the bits of
  `Retain::dynamic` are `Transition` and `Spliced` and nothing else, outside the dormant set) and every element it runs on is in a row that is a patch root (`plan.patch_root_ids`);
  `Window::set_scroll_patch_running` hands them to gpui, which puts the rows of the list that scrolled among them in `Prediction::rebuilds`, the rows it already builds
  again for a `Region` or `Clip` miss (`build_rows_in`), so a running row is built again even where its recording could be placed. A list with no builder is held (`Clock`) only when a running row is among its own runs (`!builds && places.any(runs_here)`), and a frame that moves the content of a `div`
  is held when any row runs (`runs_in_rows`): the roots of a `div` are not built again by a translate, so a run in a list's row holds a `div`'s translate as a run in a root of that `div` does.
- **The clock gate does not hold it.** `ClockAsked` says whether the last frame asked for another for a transition (`transitions`) and for anything else (`other`: a keyframe animation,
  motion, a motion value that wants frames, a scroll animation). `ScrollGate::answer` is `Clock` when `other`, or when a transition runs and `running_rows` is `None` or empty: a transition in a root that
  is not a row (the box beside the list), a run of anything that is more than a colour, or patching off (the rows then ask for whole frames, which a translate could not repeat). The rows a patch does not build
  ask for the next tick themselves: a row built (`build_virtual_child`) notes what it asked for (`Retain::add_clock_asked`, the rows are built after the page's own build said what it asked for) and asks
  for the next frame after the draw (`Retain::request_next_frame_after_draw`, which is `request_next_frame` deferred with `Window::defer`: a tick when patching, `Window::request_animation_frame_of` the view
  otherwise, and the animation of a scroll still takes the whole frame), not in it: a frame callback or a redraw request made while a row is built is an effect that a recording of the row, and the build of a row by a
  translate (`ScrollApplyDecline::Effects`), cannot repeat. A patch and the translate of the same draw are as before (`translate_follows`): the tick patches what runs, the translate builds the rows that run again.
  **A row that is only measured asks for nothing.** A row that is built to be measured and not drawn has its frame callbacks dropped, so what it asked for was never drawn: the overdraw of the list that scrolled, measured before the frame is
  classified (`measure_scrolled_overdraw`, `forget_frame_callbacks`), and the rows a list's own layout measures and drops (`layout_items` in a frame built whole: a row without a size at or past the end of the viewport,
  and the rows `measure_unshown` sizes above and around what shows). `Window::is_measuring_rows` says so (set by `Window::while_measuring_rows` around those builds only; a row that is laid out to be painted is not covered), and
  `build_virtual_child` then notes nothing in the clock state and defers no request, so the animation of a row that is only measured holds neither the translate that follows nor the frames after it. Pinned by
  `scroll-patch-hover-transition.test.tsx` (a row from index 7 that animates forever, a wheel step that brings it into the overdraw as a translate or in a frame built whole, and the next step a translate with no `Clock`).
- **A running patch root in a list is recorded and patched** (`holds_only_a_run_a_patch_follows`, which holds for a root of a `div` scroller too, below). A run in a root that is no row of a list is no row's: `running_rows` returns `None`, which the gate holds as `Clock`.

Found on the way, and pinned by the tests below:

- **A row built again twice between two frames was replayed.** The page's record of a row that a translate builds again is dropped (`Tapes::row_built`, `Retain::forget_left_rows`), so the row has none, and the epoch that keys
  the build of an element with no record was the serial of the frame, which no frame moves between two translates: the second build had the key of the first and gpui replayed its recording (the box of the
  row was left out of the registry, `getBoundingClientRect` found none). The key of a row built in a session of its own now carries how many such builds were made (`Retain::row_builds`).
- **The events of a patch are in the order a frame built whole emits them.** A frame built whole emits the events of what runs in the page's own roots in `render` and those of each row in `build_virtual_child` as the list lays out, so the roots outside
  the rows come first, each group in the order of the document. A row that a translate built again is added to the plan after the rows that were not (`forget_left_rows` takes it out of the plan first, and the build puts it at the end), and `preview` ordered the units by the plan: the
  `transitionrun` of the row that was left came after the one of the row that was entered. `Retain::preview` sorts the roots it builds by `emission_order`: the ones outside the rows of a list, then the ones inside a row, each by their place in the
  tree. Pinned by `hover-transition-patch.test.tsx` (a list before a column in the document, one commit that starts a transition in a row of each: the column's `transitionrun` is first, patching on or off).
  **A known difference.** Rows are sorted in the order of the document, which is the order the DOM fires events in. A frame built whole emits a row's events in the order its list builds rows, measurement included, which is not always the order of the document: a list scrolled
  to its end that does not fill its viewport builds upward (`layout_items` walks `cursor.prev()`), a focused row that is off screen is built after the visible ones, and rows that are only measured are built upward above the first row or after the visible ones.
  A patched frame uses the order of the document, which is what the DOM does, so the `transitionrun` and `transitionend` of two rows of the same list that start in one frame can come in a different order from a patch than from a frame built whole. Not changed: the order of the document is the one a page sees on the web.

**Measured** (`examples/profile-list-hover.tsx`, `bun profile-list-hover.tsx` with `NODE_ENV=production`: 1000 rows of 40 px with `transition: color, background-color ... 200ms`, a viewport of 400 px, a release addon, five runs of each phase, instructions of the input and the frame of a 16 ms tick, `ri_instructions`):

| | before | after |
|---|---|---|
| the hover that enters a row | built whole, mean 1.78M | patched, mean 0.72M |
| a tick of the run | built whole, mean 1.65M | patched, mean 0.60M |
| a wheel step in the run (13 of them) | built whole, mean 1.73M | translated with the row built again, mean 1.42M (a translate with nothing running: 0.42M) |
| the pointer crossing a row between wheel steps (24 crossings, 48 steps) | whole 107 frames of 86 steps a rep, mean 1.83M | patched 105, translated 46, whole 4, mean 1.46M |
| the `hover-transition` scenario of the perf gate (20 crossings of rows of a list) | 20 frames built whole | 20 patched frames, 55 units |

What is left of a wheel step in the run is the tick patch that precedes the translate in the draw and the build of the row it then makes again: skipping the patch of the rows the translate builds is not done.

### A root in a `div` scroller that runs a colour transition

A row in the flow of an `overflow: auto` `div` (or a root of it that is absolute) whose `:hover` paints under Tailwind's `transition-colors` is a patch root like any other: the
hover is a patched frame, each tick of the run is one, and a frame built whole that finds the run records the root while it goes on (`Node::holds_only_a_run_a_patch_follows`, `recording_as`),
so its ticks have a root to select. There is no decline for a patch root in a scroller (`RunningInScroller` is gone from `unpatchable`).

What made the rule necessary was that a scroll of a `div` moves its roots' recordings without a build, and a recording of a run is frozen at the instant it was recorded. So nothing may move or reuse the
recordings of a `div` scroller while a root in it runs, and the paths that could are each held or build the row again. Unlike a list's row, a `div`'s root is never built again by a translate, so the translate is held, as the translate of a unit that runs is:

| Path | Where | How it does not move a running root |
|---|---|---|
| A wheel step over the scroller (`note_scroll_moved`, the only thing that starts a translate of a `div`) | `elements/div.rs:4680`, `4733` (the routed branch and the other) | `ScrollGate::answer` (`retain/scroll_gate.rs:154`) is `Clock` when the last frame asked for another for a transition (`ClockAsked.transitions`, noted by a built frame `renderer.rs:11362` and by a patch `retain/patch.rs:538`) and `Retain::running_rows` (`retain.rs:3009`) is `None` or empty: it is `None` for a run in any root that is no row of a list. The step is a frame built whole (`scrollPatch.reasons.Clock`), which builds the root: a root that runs is on the spine (`found.dynamic`), so no frame replays or moves it. The step after the run ends translates again, once a frame at rest recorded the roots (the frames built whole while the scroller moved recorded none: the first steps are `NotRelocatable.unrooted`) |
| A tick patch and the translate of one draw | `window.rs` `translate_follows` | The patch lands first (`continue_after_patch` notes `transitions`) and the gate is asked after it, so the translate is held |
| A run that a list's row has beside one that a `div` root has | `zed window/scroll_patch/div.rs:614` (`runs_in_rows`), `retain.rs:3009` | A `div`'s translate is held when any row of a list runs; `running_rows` is `None` as soon as one run is in a root that is no row, whichever other run is in a row |
| Commits that put roots in a scroller and take them out (membership translates, D2a and D2b) | `ScrollGate::answer` builds the membership first and holds `Clock` after it, the same answer | Held: a frame built whole |
| `scrollTop = n`, `scrollTo`, `scrollBy`, `scrollIntoView`, a key, the thumb of a scrollbar | `scroll.rs`, `scroll_write.rs`, `renderer.rs:911` (`invalidate_after_scroll`) | Not translates at all: they notify with `notify_scroll_only` and never note the scroll for the classifier (only the two wheel handlers do), so the frame is built whole whether a run goes on or not |
| A smooth scroll (`scrollBehavior: smooth`) | `ScrollGate::answer` (`scroll_gate.rs:147`), `scroll::animating_in` | A scroll animation is a frame built whole (`ScrollAnimation`), and `other` in `ClockAsked` |
| A run that went to sleep: its row was taken wholly out of the clip by a frame built whole, which culls it | `ScrollGate::runs_outside_rows` → `Retain::runs_outside_rows`, `CssTransitions::moves` | The culled row's run goes on but asks for no frames (`ClockAsked.transitions` is false) and its recording is of the instant before, so a translate that brought the row back into view (a wheel step within the duration of the run) would show the colour the run had when the row was recorded. A transition that is recorded as running (`dynamic`, or `dormant` for one asleep) in a root that is no row of a list, and whose time the transition driver still moves, holds the step as `Clock`, whether a frame asked for another or not: the frame built whole builds the row at the instant of the step. The driver is asked as well as `dynamic` because `dynamic` keeps the bits of a run that ended until a frame rebuilds the root, which would hold the first step after the end of every run. It is asked of the element and of the shapes of an `<svg>` (a shape's run is a bit on its `<svg>`, its state is under the shape's id), and a time that moves is one that is not paused (`Playback::moves`): a paused transition holds its value, so a recording of it is right at any instant, and the build does not count it as a run either (`Dynamic::Transition` is set only for a time that moves), which would leave the rows of the scroller unrecorded. **A resume makes it a run again:** `play()` is a command (`Sources::commanded`), so the first frame after it is built whole, finds the time moving, sets `Dynamic::Transition` and rebuilds the root as a run; the wheel steps after it are held as `Clock` and the ticks are patches, in a `div` scroller and in the rows of a `<virtual-list>` alike (the translate there builds the row at its instant). **The hold is window-wide:** a run of this kind holds the wheel of every scroller in the window as `Clock` while it is current, and it lasts as long as the run does, its delay and duration (a paused transition holds nothing) |
| Frames built whole that move the scroller | `Retain::skippable` | A root that runs is on the spine, built; the roots that do not run are moved by gpui (`Retained::relocatable`) from recordings that do not hold the run |
| Layout patches, box roots and anchors that shift what a scroller holds | `end_anchor` (`retain.rs:2955`), `box_root` (`retain.rs:4472`) | No anchor or box root is recorded while a run is in it (`own.dynamic`, `node.vol.dynamic`), and a patch that finds a run it did not start in one is declined `RunInRelaidRoot` (`retain/patch.rs:361`). An edit of the text of a scroller in the run is drawn as a frame built whole or a patch that builds the roots as they are |
| The verifier | `Window::verify_patch` | Compares a patched tick with the root the frame built whole after it recorded, which exists now that the frame records the root |

**A root that runs and is wholly outside the clip is not patched.** A run that goes on in a row that a scroll took wholly out of the scroller's clip (a wheel or a smooth scroll while the row runs, and the hover following the scroll, which starts the run back on the row the pointer
left) would have its ticks patched, and a patch paints every operation of the root and puts them where the frame has it, so the quad that the clip hides lands in the operation log, where a frame built whole culls the row and leaves it out.
The picture and the events are the same, the logs are not, and the verifier reports one difference for such a tick. gpui declines it, `PatchDecline::OutsideClip` (zed `window/patch.rs`, `Window::patch_blocker_while_running`, which `plan_patch` asks of every root it patches, patch roots, anchors, box roots and units alike (the `<svg>` whose shape runs is a unit: a shape's run is not one a patch root may hold, so its row is none), after `patch_blocker`, only where `Retain::asks_outside_clip` says a run is what the patch paints again: a root that holds a run (`Retain::root_runs`: a tick, a hover, a commit alike), or, for a hover, a root with an element that declares a transition the hover may start (`Retain::root_may_start_run`; the property the hover changes is not matched, a hover that paints only changes a colour, a shadow or an opacity and a list that matches none of them is rare):
the box of the root where the frame has it (`RetainedState::lies_outside`, `elements/retained/scroll_probe.rs`: where it was recorded plus how far a scroll moved it since, with its `cull_outset`) has no area in common with the content mask it was recorded under
(the clip of the scroller; a root with a transform around it is not asked). It reads what gpui has current, not the bounds Ghia painted, which go stale for a culled row. The tick is counted `Hover:OutsideClip` (`Commit:OutsideClip`) and drawn as a frame built whole, which builds the row, culls it and records it where it is.
A root that is idle is patched wherever it is: a commit to a row of the overdraw that data updates (a streaming chat) stays a patch, a hover that leaves an idle row with no transition in it stays one, and `patch_blocker` and `repaint_in_place` do not decline it. A root that may lay out again (`patchable_relayout`: box roots, anchors) is not asked either, since an edit above the view of a scroller that anchors is a patch the owner keeps. The cost is one whole frame in the rare case of a scroll that is no translate during a short run.

**The tick that ends the run of an `<svg>`, or of a unit in a box root that its scroller moves, is a frame built whole** (`RunEnded`, `GpuixView::build_units`). The row that holds the `<svg>` is no patch root, so while a shape runs nothing records it; the frame after the end records it, and a root recorded around the `<svg>` leaves it, a unit, no recording of its own (gpui keeps none for a root inside a recorded region). A patch of the last tick draws the right picture, but the verifier has no recording of the unit to compare it with, and the next frame replaces the plan in any case. The decline is made after the build, as `RunInRelaidRoot` is, since a tick that ends the run is known only by what the build finds; a unit that is the row itself (a `div` with a transition) has no root above it and is patched to the end. A unit in a box root is the same case for another root: a box something runs in is recorded by no frame, and the frame after the end records it, with the unit inside it and no recording of its own once its scroller moves the box (`Retained` does not nest relocations). Only a box that a `div` scroller holds is moved (`Plan::moved_box_ids`, noted by `Retain::note_box_moved` for a box root candidate that the scroller holds, recorded, skipped or unrecorded); a box in a document with nothing to scroll is patched to the end (`hover-transition-patch.test.tsx`, the `box-fits` page); the tick that ends the last run in it would be a patch with nothing to compare (`hover-transition-patch.test.tsx`, the `box` page: a commit that edits text and recolours a row).

**A patch that starts a run in a root that is one only while the window is quiet is a frame built whole** (`RunInQuietRoot`, `Retain::starts_a_run_in_a_quiet_root`, `GpuixView::build_units`). A root that no hover that paints and no virtual list makes (the third rule of [Patch roots](#patch-roots)) is one only while nothing runs or sleeps in the window (`Retain::quiet`), and `Retain::can_be_patch_root` notes which ones are (`quiet_only_roots`). A commit that starts a transition or an animation in one (a transition that was paused is no run, so the window was quiet, and the change that replaces it starts another) leaves a frame built whole after the patch that is not quiet, which records no root there: the patch drew the right picture, but the verifier has no recording to compare it with, and the next frame replaces the plan in any case. The decline is made after the build, since a run a commit starts is known only by what the build finds. A root a hover makes is recorded whatever runs in it, so a hover that starts a run is a patch, as it was. Pinned by `web-animations.test.tsx` under `GPUIX_RETAIN_VERIFY` ("a transition replaced by another change is cancelled": a paused transition, then a style change) and the Retain unit test `a_run_a_patch_starts_in_a_root_that_is_one_only_while_quiet_is_found`.

Pinned by `scroll-patch-div-hover-transition.test.tsx` (flow and absolute rows, v3 and v4 colours: the hover, ticks, wheel steps in the run held as `Clock` and translates after it, the pictures, events and boxes against patching off and the translate off, writes, `scrollIntoView`, a smooth scroll, a drag of the thumb, rows taken out and put in with and without a wheel step, a text edit in the scroller, a run beside the scroller),
`hover-transition-patch.test.tsx` (the three div layouts), and in the same file the counters that show the OutsideClip rule (a smooth scroll that takes the row out of the clip counts `Hover:OutsideClip`, a commit to a row that runs wholly outside the clip counts `Commit:OutsideClip` and a commit to an idle one is a patch, a hover that leaves an idle row translated out of the clip is a patch) and the run that falls asleep (a wheel step takes the row wholly out of the clip, the steps back within the duration of the run are held, the same for the run of an `<svg>` shape, a paused transition that holds no step, one resumed after steps that translated its row, and the steps after the run that translate again, with the row still outside the clip; the run of an `<svg>` shape is verified for each: its ticks outside the clip count `Hover:OutsideClip`, and the tick that ends its run in view counts `RunEnded`), and the perf gate's `hover-scroller-transition` (20 crossings: 20 patched frames, 72 units, none built whole).

### Rows that come in and leave (slice G3)

A scroll that changes which rows show is a translate as well, when every row that comes in has a measured size (zed `window/scroll_patch.rs`, `elements/list/scroll_patch.rs`, `window/patch_splice.rs`; counters `membershipFrames`, `rowsBuilt`, `rowsRemoved`). gpui moves the rows that stay as before, takes the rows that leave out of the frame (their ranges in every vector), and builds the rows that come in through the builder the list was given, which is `GpuixView::build_virtual_child`: each is laid out as a root of its own, prepainted and painted in a scratch frame at the place the new position gives it, and spliced in at the head or the tail of the rows. A row whose height differs from the one the list measured is `Height` (the rows after it would be somewhere else, as only a layout puts them), and a row that defers a draw or asks for a frame declines as `Effects`; a row that comes in under a still pointer is not a reason, as the hover is not recomputed while the scroll goes on. What holds the frame whole is counted by cause under `Membership` in `held`: `Membership.unmeasured` (a row that shows has no size), `.unmeasuredOverdraw` (one in the overdraw has none: a layout would measure it), `.settles` (the list moves its own position or does not fill), `.disjoint` (none of the rows of the frame shown shows), `.noBuilder`. A row that stays can be moved by no more than the overscan its recording was made with (`Region`, half of the list's height); in slices G3b and G3c a scroll by more than that was a whole frame, and since [G3d](#overdraw-measured-and-rows-built-again-slice-g3d) a row that cannot be moved is built where it is, so only a scroll that leaves none of the rows of the frame shown (`Membership.disjoint`) is whole for it.

**A programmatic write takes the same route.** `scrollTo`, `scrollTop = n` and what they are made of (`scroll_write::finish_write`) say that the list scrolled with `Window::note_list_scrolled` (`invalidate_after_scroll`), where only a wheel did before, and notify nothing ([a key in one draw](#a-key-in-one-draw-slice-g3c)). A scroll to a row (`scrollToItem`) is applied by the render that follows and is a whole frame, as is a write while the layout is behind the tree.

**What Ghia keeps for a row.** gpui tells the owner nothing of the rows it takes out, so `TapeStore` works it out (`Rows`, `settle_rows`): `build_virtual_child` notes each row it builds, `TapeStore::shift_all` each row that stayed, and the rows of the frame shown that are in a list that moved and are neither are the ones that left. The classifier's gate folds what was built since the last whole frame into the rows of the frame shown, and a frame built whole starts them over. What a row that left wrote is taken out of the registries (the boxes, the text and start regions, the paragraphs: `Layered::replace` with nothing in its place) and its tape goes; what the rows that came in wrote is at the end of the registries, so the ones that need an order (text, start regions, paragraphs) are put where the rows of the list are, in the order of the list (`Layered::order_by_rows`). Then the page forgets the row (`Retain::forget_left_rows`): its records and dynamic entries, the patch roots and anchors under it and its entry in the rows the next whole frame sweeps. This has to be done before the next frame builds, because a row that came in again with a record would be skipped, and gpui dropped the recording the skip stands for with the row. It runs when the translate is settled (`set_scroll_patch_settled`, before the sweeps that read boxes), before a frame is built, before the classifier asks again, and, under the verifier, when the registries are described. `visibleRange` and `seen_rows` are as they were: the first is reported by the scroll handler of a wheel and by `scrollToItem`, the second is the rows built so far.

**Pinned** by `scroll-patch-membership.test.tsx` (react): a list of 80 rows of different heights, every row measured, scrolled by `scrollTo` and by wheel to bring in 1, 2 and 5 rows at the bottom and at the top, each a membership translate, with the picture, the boxes of every row, what is under points and the clicks on the rows that came in equal to the ones with the translate off; the same steps compared with the frame built whole by the retention verifier, registries included (the frame before each is built whole with nothing replayed, `rebuild`); a row that comes back is built, and one that left has no box. Also in `tape.rs` and `retain.rs`.

**Measured, slice G3b** (release addon, `A11Y=0`, ghia-bench's data). The scroll proxy (`mailbox-scroll-hover/profile.tsx`, `PHASE=scroll`, two runs): median 6.89M and 6.89M, mean 7.68M and 7.63M a tick (before: 6.88M, 7.54M), **0 of 720 ticks are membership translates**, the 328 patched ticks are the ones that were, 3.04M each. Why the others are whole, by the causes that held (a frame can hold several; the first is `reasons`): `Membership.unmeasuredOverdraw` 280 (all of the 280 frames that held `Membership`, 267 of them first), `Region` 296 (`Region.bottom` 146, `Region.top` 150, first for 22), `Hover` 299 (first for 75), `HitboxChain` 690 (stops nothing alone), `Edited` 26. No frame holds `Membership.unmeasured`, `settles`, `disjoint` or `noBuilder`. So the rows that come in are all in the overdraw of the list, which the proxy's list (`estimatedItemHeight`, overdraw 512) has not measured when the scroll gets there, and a translate that does not lay out cannot measure them: **measuring the overdraw rows inside the translate is needed** (zed) for this proxy to gain anything; the rows that show are always measured. After that, `Region` (a row that stays has moved further than its recording's overscan, or was recorded where it no longer is) and the hover that changes (a row restyled under the pointer) are what is left of the 392 whole ticks. The navigate proxy (`mailbox-navigate/profile.tsx`, `A11Y=0`, App, two runs): median 39.5M and 40.4M a key (G2: 38.5M and 39.2M), keys 9 to 30 40.6M in both (about 41M): unchanged, 21 of the 22 keys that scroll the list are `Read:Commit` at the read (the row the selection moves to is not in the frame, see [forced reads](forced-reads.md)), so the draw is a whole frame whose scroll the classifier calls `Other`, and no key reaches the translate. Pinned with the retention verifier in `scroll-patch-membership.test.tsx` with the measured rows of a list of 80, where the steps are all translates.

**Open.** The overdraw rows that are not measured (above); a scroll by more than the whole trip of a row (twice the overscan, two heights of the list and the row) or of rows recorded long before (`Region`).

### A key in one draw (slice G3c)

One key of ghia-bench's mailbox restyles the row the selection leaves and the one it comes to, swaps the detail for the message of the new row, reads layout (the detail's scroll metrics, a box in the new message) and scrolls the list to the new row. It is one draw, and each part is drawn as the slices before drew it alone:

1. The commit asks for a tick (`Dirty::LayoutPatchable`), and the read prepares the patch of the units and the anchor ([forced reads](forced-reads.md)).
2. The write to the list's offset is **quiet** (`invalidate_after_scroll`): it calls `Window::note_list_scrolled`, which asks for the draw itself and notifies no view, so the prepared patch is not discarded (a notify bumps `update_count`, which discards it). A window that does not classify the frame (`GPUIX_SCROLL_PATCH_OFF`, `setScrollPatchEnabled(false)`) is notified as a `div` scroller is, because nothing else would draw the new offset (`scroll_gate::list_write_is_quiet`).
3. In the draw, gpui finishes the patch first (the restyled rows where they stand, the anchor laid out again), then classifies the scroll from the frame the patch left and translates it, building the row that comes in (`ScrollPatchCounters::composed` counts these; the tick the patch took is not held as `Clock`). A translate that declines leaves the patch, builds the frame whole at the new offset and queues the view the write noted, so the frame shows the offset.

**What the gate says after a patch.** The classifier asks the owner whether the tree is the one the frame shown was built from (`Edited`). A patch drew the tree as it is, so `continue_after_patch` tells the gate the revision (`Retain::note_patched`): the frame shown is the frame of that revision, and a list scroll noted in the draw of the patch, or in a later draw, is classified against it. A change made after the patch is a newer revision and is `Edited` as before. A patch that declined says nothing.

**A restyled row that is not in the frame.** The preview stops a commit that restyles an element no patch root holds (`Commit`). A row of a virtual list that the frame shown does not hold (`Retain::in_row_out_of_frame`: not among the rows built since the last whole frame, which `forget_left_rows` keeps up to date for the rows a translate took out) is not that: there is nothing to repaint, and a scroll that brings it in has the list build it from the tree, which has the new style (its record of an earlier build is keyed by the element's revision, which the restyle moved). A row the frame holds with no root a patch can repaint is still `Commit` and is drawn whole.

**A row a scroll moved is a unit where it stands.** A unit is built where layout puts it, and the registries a patch publishes (boxes, start regions) would put the row back where it was built. `TapeStore::moved` keeps how far from its build each root is (a replay's delta, the shifts of the translates, reset when the root is built again), and the patcher adds it to what it publishes (`GpuixView::moved_since_built`, the nearest root that is moved, walking up the tree). The text layouts of a row are another matter: they are handles that gpui moves with the recording, and a patch that rewrote the recording of a row (zed `RecordingRewrite::relocation`) has them move the handles of the element it built, which the registries and the tape of the row did not hold. So the tape of a repainted row is its recording from then on (`TapeStore::replace_recorded_paint`: the text and start region registries take the new tape's writes in place of the old ones, the boxes are published again under it, so that the translates that follow move them with it), and the patch is compared with it at the distance the row has moved (`same_as_recorded(.., moved)` describes the text layouts of the capture that far on), where a row that was built moved by gpui's handles would read as another text.

**Measured, slice G3c** (release addon, `A11Y=0`, ghia-bench's data, two runs). The navigate proxy (`mailbox-navigate/profile.tsx`): App median of keys 2 to 30 **44.9M and 43.4M** (G3b: 39.5M and 40.4M), keys 2 to 8 32.0M and 33.8M (about 33M), keys 9 to 30 **45.7M and 44.8M** (40.6M). Keys 2 to 30 are all patches (29 of 29 `patchedFrames` and `relayoutPatches`, no `Read:Commit`: it was 21 of 22 of the keys that scroll, and no `UnknownUnit`), and the 22 keys that scroll are **0 composed**: the translate declines each of them (`Membership.unmeasuredOverdraw` 21, `Region.bottom` 17, as in G3b) and the frame is built whole after the patch, so a key that scrolls pays the patch (the read prepares it and the draw finishes it) and the whole frame, where it paid the whole frame and the prepare the scroll discarded. App-noreveal median 26.3M and 26.5M (28.7M and 28.6M; nothing in this slice is aimed at it), `PHASE=scroll` median 6.846M and 6.849M, mean 7.609M and 7.582M (6.89M, 7.65M), `PHASE=hover` row crossings median **4.702M and 4.708M** (4.118M and 4.113M): 0.13M of it is the repainted row's tape taken as its recording (`replace_recorded_paint`, 4.570M and 4.576M with it off), the rest is in the patch of a row that gpui now paints in its region and rewrites the recording of (zed `53b1476e30`). **Where the gain is.** The keys that scroll gain nothing until the translate stops declining: the rows that come in are in the overdraw the list has not measured when the scroll gets there (`Membership.unmeasuredOverdraw`) and the rows that stay were recorded more than half a list away (`Region`), which are the two things the next slice has to remove in zed: measure the overdraw inside the translate, and build a row that no longer fits in the translate instead of holding the frame.

**Pinned** by `navigate-patch.test.tsx` (Solid): five keys of the mailbox shape are each one patch, one translate with membership and no whole frame, with the picture, the boxes, the scroll metrics and the reads equal to those with patching off and with the translate off; a key that does not scroll; a restyled row that is not in the frame (a patch with no unit for it, then built with its new style by the scroll that brings it in); rows in the overdraw; a jump of more than half the list (the patch is made, the frame is whole at the new offset); the rows after a drift past the overscan; a whole frame between keys; a scroll write with no commit with the translate on and off. Under the retention verifier the detail does not change (below).

**Under the verifier, a patch of a unit and of an anchor together reads as a mismatch.** `PatchTrace::in_place_scene` is the scene as the patch wrote it in place, taken before the splice of a relayout patch of the same patch changes the scene, so a patch of a row and of the detail together is compared with a frame that has the splice's effect. Each alone passes, and the picture of the patch equals the frame built whole's (the tests compare it with `captureShownFrame`); it is the check that is stale. The tests keep the detail's message under `GPUIX_RETAIN_VERIFY` (zed would have to leave `in_place_scene` out when a splice follows).

### Overdraw measured and rows built again (slice G3d)

The two things G3c's measurement left holding the translate are done by zed (`32ab4df63c`, `ListState::measure_overdraw` and `Prediction::rebuilds`), and Ghia keeps the bookkeeping of what they do.

**The overdraw is measured inside the draw.** When a list scroll is noted, before the classifier reads the list, gpui measures the rows in the leading and trailing overdraw that have no size, as `layout_items` does (`render_item`, then laid out as a root at the content width, `MinContent`), so the extent, the clamp of a wheel and the thumb are the ones a frame built whole leaves, and `Membership.unmeasuredOverdraw` is held only when a row that shows has no size. The measuring runs `build_virtual_child` for those rows, which does there what a whole frame's `layout_items` does: `seen_rows` and `Retain::begin_row` note the row, the row gets its tape (empty: nothing is painted), and nothing is written into the registries, since the registries are written by paint and the rows are not painted. `visibleRange` is reported by the scroll handler and `scrollToItem` and is not touched. Rows the list measured above the scroll position at another height than it estimated move the position, as they do in a frame built whole, and the translate shifts the rows by it.

**A row that stays and no longer fits is built again.** A row whose recording does not cover the clip at the place the scroll puts it (`Region`, half a list's height from where it was recorded) or meets a clip differently (`Clip`) is taken out and built where it is, as a row that comes in is: `rowsBuilt` counts it, `rowsRebuilt` says how many of those stayed. It is not moved, so it is not among the roots `set_scroll_patch_moved` is given, and its frame is a membership translate.

**What Ghia keeps for a row built again.** The frame shown holds the row, and the build writes what the row writes a second time, so `TapeStore::row_built` (told by `build_virtual_child`, with whether the build records, which a pass that only lays out does not) says the row is one of the frame shown, built again:

- what the row wrote before is taken out of the registries before the build writes (`text::replace` with nothing in its place: the text, start regions and paragraphs of the lists the old tape stands for and nest, and the boxes of the elements it wrote, which the build writes again as it paints them), so each is in them once;
- the page forgets the row as it forgets a row that left (`Retain::forget_left_rows`: its records, dynamic entries, patch roots and anchors, so the row is built, not skipped with a record of the build gpui drops with the part it takes out, and is entered once among the patch roots and anchors, which a translate does not build the plan of again);
- the tape the build sets (`TapeStore::set`) is the row's from then on, with no distance from its build (`moved`), and the row is among the rows that were built, so `settle_rows` does not take it for one that left and puts what it wrote where its row is in the order of the list (`Layered::order_by_rows`).

A frame that keeps no row in place and builds every row it shows (every kept row missed its region) has moved the rows all the same: `settle_rows` runs for it too (`Rows::rebuilt`), where it used to run only for a frame that moved a row in place, and the rows that left have their writes taken out. Found by the retention verifier with the registries compared: the boxes of the rows that left were still there.

**A patch of a row costs what the registry has read.** `Layered::replace` (a patch that lays an anchor out again, one that repaints a row, and the rows that left) took every replay a registry had not read yet out of its box to look at each write, and asked for each write whether the old roots hold it. It now looks at the replay as a whole, and keeps what `new` writes as a replay at the place of the first old one, and remembers the answer for the owner it just asked about: a hover that crosses two rows of the mailbox 4.70M a crossing, 4.62M. It also works in place: it asks once for each owner it meets, drains the runs of writes the old roots hold (a registry that was not rebuilt since many patches holds thousands of replays, and moving the rest of them into new vectors was most of the call), and puts the replays of `new` where the first run was with one splice, which moves nothing after it when it takes out as many as it puts in. The call is a few microseconds on the mailbox crossing (the registries hold about fifty slots); the change shows in a run of patches with no frame built whole between them (`PHASE=hover RAW=1 LOOPS=300`), where the start region registry used to grow by a slot for each patched row (see the next paragraph) and the call was 16% of the draw's self time, 2.6% with the growth in place.

**A prepared patch writes no start region from its publications.** A patch is prepared (`prepare_resolved`) by laying out and prepainting its roots into the scratch frame, and the publications that prepaint queued (the painted boxes of `track_host_bounds`, which a read between the preparation and the draw needs) run at once, in `Window::publish_prepared`, outside the tape of the root: nothing records them and `owner()` is 0. A box is replaced by its id, but `record_start_region` adds to the start region registry, and the copy it made belonged to no root, so no patch took it out: one slot for each element of each patched row, for as long as no frame was built whole (300 loops of 18 crossings of the mailbox made `pending` 10,811 slots long, and every patch walked it). The paint of the patch writes the start region too, on the captured tape, and the registry takes that one (`replace_recorded_paint` for a row, `publish_captured_start_region` for a unit). So `track_host_bounds` writes it from paint only, not in a pass that only lays out (`Window::is_layout_pass`), which is what the replay of a layout tape already assumed (`Phase::Layout` puts back the writes of `write_in_layout` alone). **Pinned** by `hover-patch-registries.test.tsx` (react): forty crossings of a list and of a column of rows (every second row `userSelect: "none"`) after three, patched, leave `getRegistrySlots()` (the slots each registry holds, test-support) as they were, and a press on a row selects, or does not, as it does on a page never hovered. It failed before (start regions 28 to 348 in the list, 156 to 2076 in the column). Text, painted text and paragraphs were not growing.

**Measured, slice G3d** (release addon, `A11Y=0`, ghia-bench's data, two runs). The navigate proxy (`mailbox-navigate/profile.tsx`): App median of keys 2 to 30 **38.3M and 38.3M** (G3c: 44.9M and 43.4M; G3b: 39.5M and 40.4M), keys 2 to 8 31.8M and 31.4M, keys 9 to 30 **39.0M and 39.2M** (45.7M and 44.8M). 29 of 29 keys are patches (`patchedFrames` and `relayoutPatches`), and of the 22 keys that scroll the list **21 are composed** (a patch and a translate in one draw, 21 membership frames, 42 rows built of which 21 were built again, 21 removed) and one is whole after its patch: the first scroll, which shows the scrollbar thumb (`Thumb.appear`). No key holds `Membership.unmeasuredOverdraw` or `Region`. App-noreveal median 26.3M and 26.5M (G3c: the same). The scroll proxy (`mailbox-scroll-hover/profile.tsx`, `PHASE=scroll`): median **5.557M and 5.554M** (6.846M and 6.849M), mean 7.588M and 7.613M (7.609M and 7.582M): 396 of 720 ticks are translates, 43 of them with membership (0 in G3b) that built 58 rows, 43 of them again, and took out 14; the 324 frames built whole are held by the `Hover` of the row under the pointer for 302 (the largest cause now), by `Membership.unmeasuredOverdraw` for 14 (the first scroll over rows the list has not laid out, which measuring the overdraw cannot do while a row that shows is unmeasured) and by `Edited` for 29. `PHASE=hover` row crossings median **4.617M and 4.615M** (4.702M and 4.708M; G3b 4.118M and 4.113M).

**Pinned** by `scroll-patch-membership.test.tsx` (react): a list whose rows are not measured, scrolled by `scrollTo` and by wheel through four of its heights and back in steps of two thirds of its height (more than a row recorded where it showed can be moved by): each step is a membership translate with rows built, some of them again, no frame built whole, and the picture, the boxes (text included), what is under points and the clicks on every row that shows are what the translate off gives; the same steps compared with the frame built whole by the retention verifier with the registries (every second step, the one after a compared frame being built whole), where the boxes of the rows that left were found stale. `navigate-patch.test.tsx` (Solid): the fifth key of the drift case builds a row again in the same translate and is no longer a frame built whole. `scroll-patch-classifier.test.tsx`: fourteen wheels of 5 build rows again and hold the frame for no `Region`. `tape.rs`: a row built again is in the registries once, a frame that kept no row takes out the rows that left, a pass that only lays out builds nothing again.

**Open.** A wheel after a programmatic write that was a translate drops the write (zed `list.rs`, the wheel handler keeps `scroll_top` from the last frame built whole). The hover held 302 of the 720 ticks of the scroll proxy; slice G3e below removes it.

### Under a wheel (slice G3e)

A wheel over a list moves the rows under a pointer that stays, so the row under it changes every row height. The hover does not follow
that: a scroll marks it dirty and it is recomputed when the scroll ends (500 ms after the last tick of a mouse wheel, 100 ms after a
trackpad lift) or after a build that changed the page, as in Chrome ([scroll.md](scroll.md#the-hover-under-a-still-pointer)). So `Hover`
holds a translate only for a pointer that moved, and a wheel under a still pointer is a translate whatever the rows have for a hover (a
paint, a layout); the rows' hover is not asked of the owner.

- **Who paints the hover.** The frame that translates the rows has the hover of the frame before. When the scroll ends the window follows the
  hover (`events/hover_after_scroll.rs`): it finds the row the pointer is over now and asks for a tick, which the draw after takes as any
  hover that paints: `Retain::preview` names the row that lost the hover and the row that got it, `Window::patch_blocker` accepts them (a
  row a translate moved keeps its unit, and a patch of it is painted in its region and rewrites its recording), and gpui writes the two
  rows' primitives where the translate left them. A hover that restyles by more than paint is a frame built whole
  then. `scroll-patch-hover.test.tsx` ends each scroll with `advanceTime(500)` and the frames it asks for.
- **`Hover:Relocated` is a row gpui cannot paint in its region.** A frame built whole after a scroll replays the rows from the recordings
  made where they were, with a delta. Such a row is a patch unit where it stands, as a row a translate moved is: the patch of it paints in its
  region, puts the result `delta` away and rewrites the recording, so a translate that follows moves what the patch painted. A row is
  declined `Relocated` (a frame built whole) when it holds a scroller that the user scrolls (the wheel or the keys scroll it) or that has a
  non-zero offset (`ScrollerRecord::blocks_moved_patch`), under a mask other than the one it recorded under, or recorded culled or direct.
  A box with an overflow other than visible that only code scrolls, and has not (every ellipsized `overflow: hidden` line of text), is not
  one: its offset and extent are relative to its padding box, which moves with the row, and the bounds its handle reports move with the
  recording. `scroll-patch-hover.test.tsx` (live resync) wheels a row at a time with and
  without the rows built where they stand first (`rebuild`), has every wheel a translate, and the hover colour on the row under the pointer
  when the wheel stops, in both; "a row a frame built whole put elsewhere" holds the translate by an edit in the draw of every second wheel (the
  frame built whole replays the rows at the new place), and checks the colour of every row after the scroll ends of each step, under the
  verifier too. gpui: `hover_patch_tests.rs`. The scroll proxy with `HOVER_RESYNC=live` (`PHASE=scroll`, plain app, `A11Y=0`): 668 of 720
  ticks are translates and 52 are built whole (`Edited` 51, `Hover` 1: the commits of the windowed list, and the tick of the hover that
  follows each of them), 3413.0M instructions; the hover followed every crossing before, and 407 of 720 were translates with 313 built whole,
  5013.7M.
- **A fully clipped primitive in a `div` scroller (open, zed).** Under `GPUIX_RETAIN_VERIFY` the three wheel and `scrollTo` cases of
  `retained-scroll.test.tsx` (a `<div>` scroller of rows with an avatar and two texts, not a list) report a patched frame that differs from
  the one built whole by a primitive that the patch has and the frame drops because it is clipped away: the avatar's quad at y -48 (40 by 40,
  under the scroller's content mask, which starts at 10) or a glyph at y -19, of a row the scroll left partly above the clip and that the
  pointer entered or left. The pictures are equal. It reproduces with rows of a `div` with a `hover` background, a 40 by 40 `div` and a
  `text`, in a `div` scroller of height 300 with `overflowY: auto`, scrolled by `scrollTo(top)` to 224 and 230 with the pointer moved into the top row and
  out of it, the verifier on; the same rows in a `<virtual-list>` do not differ. Nothing of Ghia's writes a primitive. A patch of a row painted in its
  region puts what it painted into the scene with `Scene::replay_translated` (`scene.rs`, `TranslatedOperations::translate_primitive`), which cuts the
  primitive's content mask by the clip but does not leave out a primitive that is wholly under the clip then, as `Scene::place` does for one that
  a frame built whole paints. Not fixed here: the engine is zed's.

**Measured, slice G3e** (before the hover stopped following the wheel, see above; release addon, `A11Y=0`, ghia-bench's data, two runs; zed at 6231b52b34). The scroll proxy
(`mailbox-scroll-hover/profile.tsx`, `PHASE=scroll`): median **4.369M and 4.365M** (5.557M and 5.554M), mean 7.148M and 7.134M (7.588M and 7.613M);
**693 of 720 ticks are translates** (396), 339 of them with membership (43; 841 rows built); the 27 frames built whole are `Edited` for 26 and
the `Hover` of the pointer's first position for 1 (`Membership.unmeasuredOverdraw` 13 and `Thumb.appear` 1 are held by these as well),
The mean moves less than the median because the hover
patches that follow a crossing are not in the proxy's ticks, which draw one frame (see above). `PHASE=hover` row crossings median
**4.595M and 4.597M** (4.617M and 4.615M; 18 of 18 patched). The navigate proxy: App median of keys 2 to 30 38.5M and 38.6M (38.3M and 38.3M),
keys 2 to 8 31.8M and 31.3M, keys 9 to 30 39.1M and 39.25M, 21 of 22 scrolling keys composed; App-noreveal 26.4M and 25.7M (26.3M and 26.5M): the
navigate proxy has no wheel, and the zed bump does not move it.

**Pinned** by `scroll-patch-hover.test.tsx` (react): rows of 40 with a hover background in a view of 100, every row measured and built where it
stands, wheel steps of 15 and 5 under a still pointer across four row borders: every step is a translate, `held.Hover` is 0, no frame is built
whole (`getPaintedFrameCount`) and no crossing is repainted while the wheel goes on; 500 ms later one patch (`patchedFrames`) paints the hover on
the row the pointer is over, and the picture and the boxes after each step and after the end are equal with the translate off; the row under the
pointer and `getElementsAt` are equal too (asking for them draws a frame built whole, so a run of its own); rows with a `pointerenter` listener are
translates too; and under the retention verifier the steps are translates compared with a build.

### A row of a list is recorded for its travel (slice G4a)

A row was recorded with the overscan of any scroller, half the height of the list, so a row that travelled further than that since the
frame that recorded it did not fit (`Region`: the region it was recorded in, moved by the scroll, no longer covers the clip) and was built
again where it is, in the translate (`rowsRebuilt`, [slice G3d](#overdraw-measured-and-rows-built-again-slice-g3d)): one row for each row that
came in, 3.6M instructions or so a row and a layout pass of the row. `Scroller::of_list` now records a row for the travel of a row that shows.
A row is recorded when the list builds it, up to the list's overdraw outside the clip, and is replayed until it leaves across the
viewport, so it travels the overdraw, the viewport and its own height; the box of a row that has never painted is not known, and a root is
at most `ROOT_VIEWPORTS` (2) viewports tall, so the overscan of a row is three heights of the list plus the overdraw (`Scroller::of_list`,
`overdraw` read from the list's config where the row is built). A scroller that is no list (`Scroller::of`) records a root for the same travel less the overdraw: a viewport of the scroller (its height, its width, or the larger, as it scrolls) and `ROOT_VIEWPORTS` more, where it used to have half a viewport (it still has half of its window-sized stand-in before its first layout: the window is several times the viewport of a scroller in a dialog, and the extra band would be prepainted for nothing, then culled and built again by the first scroll), and a root was built again for `Region` at about 4 a tick at a 30 px wheel step (TanStack Virtual's rows in the stack mailbox).

The region is bigger, not the row: what a recording holds is the box of the row cut by the region, and a row the list builds is within
the overdraw of the clip, so every row is recorded whole as it was when the overscan was bigger than the distance of the row from the
clip. The overdraw is 512 by default, which is more than the 358 of the old overscan of the proxy, so a row 358 to 512 px outside the clip
was culled by its parents (`cull_outset` plus the overscan, `Retained::cull_outset`) and is now prepainted and painted in its region
when the list builds it: once, where it was built again when it came in. What a frame built whole emits does not change, since placing
the recording drops what the clip around cuts away entirely (`Scene::place`).

The overscan is the distance a row is kept at, and the region reaches past the clip by the whole trip a row kept at that distance makes, `2 * overscan + 2 * the clip + the row's reach` (zed `Relocation::new`), where it reached the overscan past the clip. A root that is recorded as it enters what is kept (a chat message 3 viewports below the clip) therefore still covers the clip when it has crossed it and is carried past the far edge, and does not miss `Region` twice in a trip (as it showed, and once more on the far side while it was hidden, each a whole frame on a 500-message chat: 404 of 720 wheel ticks). `Region.top` and `Region.bottom` now count a root recorded outside what is kept (a list's overdraw beyond the cull) and a jump by more than the trip.

**Measured** (release addon, `A11Y=0`, ghia-bench's data, two runs). The navigate proxy (`mailbox-navigate/profile.tsx`): App median of keys 2 to 30
**36.9M and 36.1M** (G3e: 38.5M and 38.6M), keys 2 to 8 33.9M and 31.6M, keys 9 to 30 38.9M and 37.3M; a key that scrolls builds 1 row
(`rowsBuilt` 1, 21 of 22 composed) and builds none again (`rowsRebuilt` 0, it was 1), and no key counts a `Region` miss. App-allstatic (only
the list scrolls) 9.6M and 9.6M (about 12.5M), App-noreveal 26.3M and 26.4M. The scroll proxy (`PHASE=scroll`): median 4.358M and 4.223M
(4.369M and 4.365M), mean **5.511M and 5.520M** (7.148M and 7.134M): the translates are the same 693 of 720 ticks, and what they cost less is the rows
that came in at a tick; no row is built again. `PHASE=hover` row crossings 4.598M and 4.604M (4.595M and 4.597M).

**Pinned** by `scroll-patch-membership.test.tsx` (steps of two thirds of the list's height through four heights and back, by `scrollTo` and by
wheel): rows come in (`rowsBuilt` above 0), `rowsRebuilt` is 0 and `relocationMisses.Region` is 0, and the picture, the boxes and the clicks are
what the translate off gives, with the retention verifier too; `scroll-patch-classifier.test.tsx`: a hundred wheels of 5 (five heights of the
list) build no row again and hold the frame for no `Region`; `navigate-patch.test.tsx`: the fifth key, which moved the rows by more than half
the list, builds a row that comes in and none again. `retain.rs`: `Scroller::of_list` records for the overdraw and three heights of the list
(the window's before the first layout). A row built again for `Clip` or `Place` is still built where it is, and `rowsRebuilt` counts it: gpui's
tests pin that.

### The work of a restyle and of a build, per element (slice G4c)

A profile of a navigate key (a restyle of two rows, a swap of the detail and a scroll of the list) found cost in the per-element code that no
patch changes, and three pieces of it were the same question asked again of the same answer:

- **A restyle that only paints is judged once for its styles.** `RetainedTree::set_style` asks whether a restyle is one a patch can follow
  (`hover_paint::restyle_paints_of`): it resolves each style under every state either declares and compares the two, and the compare
  parses the border shorthands of every side again. The answer is a function of the two styles, which `StyleMemo` (`style_memo.rs`) keeps by the addresses of the two interned
  styles. The address names the content because a shared style is not changed; the memo holds `Weak` references so the address is not given to
  another style while the entry lives and `StyleTable::sweep` still frees the styles, and it has 512 entries. The tree part is asked each time.
- **The scan of a subtree for a patch root** (`Retain::scan_patch_root`, once per revision of a subtree) asked `paint_hover_of` of every
  element in it, which is the same two resolutions and border parses: `paint_hover_of` is the style part, kept the same way
  (`Retain::hover_scans`).
- **`TapeStore::same_as_recorded`** (every patch of a row asks it, to know the patch only repainted) rendered every write of both tapes through
  `format!` and `Debug` and compared the strings. It compares the writes by what they hold: the box without its matrix, culled and facing
  flags, a text by key, position, text, group, line and cell, a start region by its box, a logged text, a measurement with the parent content each
  reads now. A paragraph write has no comparison of its own and is still compared by its words. Floats are compared by `==`, so a box at -0.0
  against one at 0.0 is the same where the words differed; they paint the same. The words stay under `cfg(test)` as the oracle.

The profile's other costs of `build_element` (a `StyleDesc` clone and drop about 7%, allocation 11%) were looked at and not changed: the
style derivations it reads (a container fold, `var()` resolution, content visibility, the underline offset) clone
only for a style that they change, and no clone of a style that stays the same was found. `getBuildCounters().styleDescClones` counts them.

**Measured** (release addon, `A11Y=0`, ghia-bench's data, two runs, alternating with the build before the slice, which is the zed bump alone: the
snap cache of zed `2b2da134c4` is in both). The navigate proxy (`mailbox-navigate/profile.tsx`, 51 keys), median of keys 2 to 30 and of keys 10 to
50 (the proxy app's own windowing runs out of mounted rows after key 52, so the warm window ends before it): App **32.0M and 32.1M** (30.8M and
30.8M) against 33.6M and 33.2M (32.0M and 31.5M) before; App-detailstatic 14.0M and 14.2M (13.7M) against 15.4M and 15.3M (15.0M and 14.9M);
App-noreveal 22.4M and 22.4M (19.3M) against 23.7M and 22.8M (19.7M); App-allstatic 9.4M and 9.5M against 9.6M and 9.6M (nothing restyles).
Against G4a the zed bump alone took App from 36.5M to 33.4M and App-noreveal from 26.4M to 23.2M: the snap cache computes the marks of a text
once for its widths, 15 times a key (`snapComputations`, 9 to 19) where a layout takes them 39 times (`snapCacheHits`, 21 to 52; 72% of the
wrapped layouts that need marks), and the lists of line ends 9 times (`endReshapeComputations`, 5 to 12). By piece, two runs each of builds with the commits
up to it, App and App-detailstatic: the tape comparison took 0.35M and 0.65M, the restyle memo 0.75M and 0.25M, the scan memo 0.25M and
0.35M. The hover row crossings (`PHASE=hover`) are **3.655M and 3.664M** against 4.586M and 4.601M, all of it the tape comparison (3.670M with
that commit alone): a patch of a row asks `same_as_recorded` for each row it repaints. The scroll proxy (`PHASE=scroll`) median 4.325M and
4.343M against 4.345M and 4.336M, mean 5.479M and 5.465M against 5.515M and 5.516M: nothing in the slice is on the path of a translate.

**Pinned** by `hover_paint.rs` (the memo's answers for twelve styles against each other, above a child with and without a transition, twice, equal
those of `restyle_paints_of` and `paint_hover_of`), `style_memo.rs` (an answer is computed once for a style and for an ordered pair, a
memo that is full lets go of the styles nothing holds) and `tape.rs` (nine variants of a root compared by what they hold and by their words, at
two moves of the text layout, give the same answer for every pair).

### A row the list does not have to build to measure (slice G4e)

A list scroll that brings a row into the overdraw measured it first: the list built the row and laid it out in a scratch frame, threw the
frame away, and built the row again when it showed (a profile of the allstatic key put 37% of it, 3.3M instructions, in `measure_overdraw`).
A row whose root style fixes its border box needs no measuring, so the owner tells the list
(`ListState::set_exact_item_size`, [scroll.md](scroll.md#virtual-lists), `list_sizes.rs`): the overdraw of a scroll is measured from the
declarations with no scratch frame, and a row that shows is checked against what it was told (`scrollPatch.declarationMismatches`, 0 in every
test and measurement). `scrollPatch.rowsMeasuredByLayout` and `rowsMeasuredByDeclaration` count the rows measured each way. The proxies'
rows (`position: relative`, `height: 72`, a bottom border, a paint-only hover) are declared, and none of their rows is measured by layout.

The declarations are read from the tree when a list's rows change, and only for the rows whose revision changed: a first version read all 60
rows at every restyle of two, which cost App-noreveal 1M a key, and costs nothing now (22.3M and 22.2M against 22.5M and 22.6M with the
switch off).

**Measured** (release addon, `A11Y=0`, ghia-bench's data, two runs each, back to back with `GPUIX_LIST_SIZES_OFF=1`, which is the build
before the slice with the zed bump). The navigate proxy (`mailbox-navigate/profile.tsx`, 51 keys), median of keys 2 to 30 (10 to 50): App
**28.1M and 28.8M** (26.8M and 26.8M) against 28.8M and 30.1M (27.6M and 27.6M) off, and 32.0M (30.8M) at G4c, the rest of that being the zed
bump (the sort that moves each item once, the scene made once for a patch and a translate, `deferredSceneRebuilds` 1 a key that scrolls);
App-allstatic **8.6M and 8.6M** (8.7M) against 9.4M and 9.4M; App-noreveal 22.3M and 22.2M (19.2M and 19.3M), unchanged by the slice (22.5M and
22.6M off). Per key `rowsMeasuredByDeclaration` is 1 (0 to 9, 53 over the 51 keys, the nine of the first draw), `rowsMeasuredByLayout`
is 0 on every key where it was 1 (0 to 9, 53) with the switch off. The scroll proxy (`PHASE=scroll`) median **3.185M and 3.182M** against
4.270M and 4.213M off and 4.33M at G4c, mean 5.008M and 5.017M against 5.406M and 5.398M (5.47M); the membership translates (333 of 720
ticks, 286 rows built) cost a median of 5.58M against 6.56M. `PHASE=hover` row crossings 3.654M and 3.653M against 3.663M and 3.660M
(3.66M): they build no row that is not shown.

The saving is the scratch layout and not the shaping: a text laid out in the scratch frame is a hit in the line layout cache when the row
is built where it shows, so the shaping the declaration avoids in the scratch frame is paid by the row that shows, and a key that brings one
row in saves about 0.8M, not the 3.3M the scratch frame took (App-allstatic per key: `elementsBuilt` 9 against 18 and `layout.nodesCreated` 24
against 24 to 50 on the keys that bring a row in, `layout.shapes` 5 against 5, 210 over the keys against 205).

**Pinned** by `list-exact-sizes.test.tsx` (react): 34 row styles (a height in px, with a position, a width, padding, borders of 1, 3, 0.4, 1.5
and 2.5 px, a height below its padding or border, margins, a flex and a grid container with and without a width, a fractional height, a hover
and a transition that paint) are laid out at the size they declare (`declarationMismatches` 0, no row measured by layout) and are the
same list as one that is not told (boxes, scroll extent, picture with the thumb, after wheels and `scrollTo`s down and back); styles that
leave the box to layout (no height, `%`, `em`, `calc()`, min and max sizes, an aspect ratio, an absolute position, a hover that pads, a
transition of the height) declare nothing; a list of both measures by layout only the rows that are not told; 120 rows of which most are
never shown are not built to be measured (`elementsBuilt` below that of the list not told); a windowed list; a row whose height changes.
`scroll-patch-classifier.test.tsx`: a row never measured is a translate when its style declares its size and `Membership.unmeasured` when
it does not. The unit tests of `list_sizes.rs` pin each condition of the declaration, and the zed tests (`exact_sizes`) the list.

### The window of a list moves under keys (slice G4d)

The navigate proxy windows its rows from `onVisibleRange` (`WINDOW` 60, `windowStart` from the start index), and `scrollTo` reported no range
(see [scroll.md](scroll.md)), so its window stayed at the first 60 rows and the list was blank from key 52. A write now reports the range, the
window moves every ten rows, and the rows past it are mounted and painted (`SHOT_DIR=dir SHOT_KEYS=52,70,120` of the proxy writes the frame shown
after those keys; the list shows the selected row at keys 52, 70 and 120).

**Measured** (release addon, `A11Y=0`, ghia-bench's data, two runs, `KEYS=120`). Median of keys 2 to 30 (10 to 50): App **29.5M and 28.2M**
(28.7M and 28.0M) against 28.1M and 28.8M (26.8M and 26.8M) at G4e, the window moving at key 44 now and at 54, 64, 74, 84 and 94 after it
(a move is a key of 44M to 66M against 20M to 30M: the rows of the new window are mounted and the old ones unmounted). The 69 keys 52 to 120,
which were blank before: median **25.6M and 25.2M**, mean 28.6M and 28.6M. The scroll proxy (`PHASE=scroll`), which wheels, reports the same events as before and is
median 3.171M and 3.192M, mean 5.004M and 5.018M (3.185M and 3.182M, 5.008M and 5.017M).

### A step of the scrollbar's fade is a thumb repaint (S4.3b)

The hold of a list's bar ends and the bar fades over 200 ms. Each step was a frame built whole (`request_animation_frame`, then `ScrollAnimation`
for the patcher and `Thumb.alpha` for a translate): 32M for the first (43 elements built), 5M to 9M for each of the rest, and, since the rows of a
list after a wheel are held by recordings made where they were, each of those frames replayed them with a delta and **relocated** them, so the
hover crossings after a wheel met `Hover:Relocated` (7.4M each instead of 3.5M, [Hover patches](#patch-roots)). Nothing but the alpha of the
thumb changes in a step, so a step is not built.

- **The owner says what the thumb is painted as now** (`ScrollThumbRepainter`, the third closure `Window::paint_scroll_thumb` takes, beside `plan` and
  `moved`). Ghia's is `scrollbar::repaint_thumb`: the color of the thumb at the instant of the tick, or a `ScrollThumbMiss` when more than the alpha
  changed (the thumb would move, grow, appear or lie on another track; the pointer thickens the bar, which paints a track under the thumb; the offset moved,
  which is a scroll's frame). `paint_scroll_thumb` returns whether the frame notes the bar, and a window that does not (scroll patch off) keeps asking for built frames.
- **`Window::plan_scroll_thumb_repaints`, then `Window::repaint_scroll_thumbs`.** The first asks every bar of the frame shown and writes nothing; the second
  writes the color over the operation of each thumb that differs, found by the scroller and axis of its bar when it writes and not by where the frame kept it at the plan
  (a splice between the two moves the thumbs; a thumb a splice replaced since the plan is not written, the build painted it in the color of now) (the quad's background under the element opacity it was painted with, nothing else of it),
  in place in the scene when the operation fits (`Scene::patch_in_place`) and by making the scene again otherwise, sets that the frame is presented, counts
  `PatchCounters::thumb_repaints` (`getPatchCounters().thumbRepaints`) and runs the owner's `done`: the bar's alpha and `painted` state, the next tick while it fades, the
  timer for a hold that began again. A miss is a tick the patcher declines (`unpatchable["Thumb:Alpha"]` and the like), drawn whole in the same draw.
- **The ticks.** A bar that only fades (`State::steps_thumb`: a list's, nothing thickening, no gutter to settle, and the frame noted its thumb) asks for its next
  step with `request_tick` (`on_next_frame`) and not `request_animation_frame`, and its hold timer fires `Window::request_tick` and not `notify_paint_only`, so no view is
  queued (`PendingView`). `scrollbar::needs_frames()` and `scrollbar::stale_at()`, which `preview_tick` and the translate's gate read, leave such a bar out
  (`needs_frames_of_a_build`, `stale_for_a_build`): the tick is `Retain::preview`'s like any other, with no unit when nothing but the bar changed (`emptyTicks` and `thumbRepaints`
  both count it, 0.16M a step) or with the units of a hover in the same draw (the crossing and the step are one patch). The patcher plans the thumbs after it built the units
  and writes them after `repaint_in_place` accepted, at the instant the units were built at (`scrollbar::sample_at`), which the frame that checks the patch is built at too.
- **The last step leaves the thumb a quad with no color,** where a frame built whole paints none: the hitbox of the bar stays until a frame is built (the pointer
  that enters the strip builds it: the bar's move listener sees the hitbox hovered, notifies the view, and the prepaint of that frame has no hitbox; a press in the meantime
  is ignored, `State::alpha` is 0), and the draw orders after the quad are one apart from that frame's. The verifier compares pictures there and not scenes
  (`PatchWindow::thumb_vanished` keeps the written-in-place scene out of the comparison until a frame is built whole).
- **A wheel while the bar fades** is the same `Thumb.alpha` translate decline as before (the hold starts again at alpha 1; the closure the translate reads is
  given the alpha the repaints left, `shown_alpha`, so it compares against what is on screen).

Tests: gpui `scroll_patch_tests.rs` (`a_thumb_repainted_with_no_scroll_is_the_frame_built_whole`, `a_thumb_that_is_the_same_writes_nothing_and_tells_no_one`,
`a_bar_that_says_it_cannot_be_repainted_alone_writes_nothing`), `scrollbar.rs` (`a_thumb_that_only_fades_is_repainted_and_a_bar_that_thickens_is_built`), Solid
`hover-after-wheel.test.tsx` (a windowed list wheeled 360 down and up under a still pointer, then 170 ticks: no frame built whole during the hold and the fade, steps
counted as `thumbRepaints`, no tick declined, the pictures of every sixth tick equal those of patching off, and the first sweep of the pointer is patched at each crossing,
also under `GPUIX_RETAIN_VERIFY=1`). Measured (`AFTER_SCROLL=1 PHASE=hover A11Y=0`, release addon): see the plan log of S4.3b.

## Limits

- **A tick that gpui or gpuix cannot patch is a full frame, and says why.** A subtree of more than 256 elements is built whole
  (`unitsOversized`, `TooLarge`). A `position: fixed` element is no unit (`Excluded:fixed`), where an absolute one is. A loop on an
  element that holds an absolute box against a block outside it is `Escapes`. A scroll animation, a scrollbar that thickens or a bar of a scroll container that fades (not its hold; a list's fade is a thumb repaint), a layout-only
  pass since the last full frame, the pointer, focus, a scroll, a measurement or any change that is not the clock (a hover or a
  commit that only paints is answered by a patch, see [Commit patches](#commit-patches)) make the tick a
  full frame (`getPatchCounters().unpatchable`). A scroll animation is always asked for as `request_animation_frame` and drawn
  whole. The run of an `opacity` or transform animation starts and ends with a whole frame.
- **A hover frame still scales with the roots it replays**, so culled cards are not free there (see above and
  [retention.md](retention.md)).
- **Layout-driving loops are full frames** ([units](#units)).
- **The glyph `d` morph** costs a parse, a raster and a texture a tick; the tape is compared through strings. Not changed ([what
  a patched tick still walks](#what-a-patched-tick-still-walks)).
- **An `<svg>` whose paint would start a job** is whole for one frame ([`<svg>`](#an-svg-is-culled-like-a-box)).
- **Open, `Unsteady` from FF's showcase.** It stopped reproducing with the same release addon and no change to the build or the page: first `Unsteady` 68 a second, then `Outside` 64 a second. The cause was not found (a different display state of the machine was suspected and not shown). The `<svg>` with no area is the class that reproduces `Unsteady` in a test and is fixed and pinned ([`<svg>` waiting for its raster](#an-svg-waiting-for-its-raster-and-motion-under-display-none)), but it is not proven to be the showcase's cause.
- **Open, FF's skipped ThinkingIndicator cards.** FF reported cards that were skipped and hold a ThinkingIndicator (a `motion.path` `d` loop and a CSS colour loop per letter) taking an idle page from 4 to 6% CPU and 0 whole frames a second to 20 to 23% and about 72 a second. It was not reproduced in the test renderer ([skipped content](#skipped-content-97)); it needs a measurement in a real window.
- **Open, iteration listeners.** They are asked again when the tree's revision moves, so a page that commits at every frame walks the
  path of each iterating dormant element at each.

## Breaking changes

A paint-only animation on content a frame walked culled does not build or draw: its clock, its events and `getAnimations()` move at
ticks that present nothing, as Chrome runs the animations of content it does not show. `animationiteration` and the other events
come at the frames a per-frame tick gives them, and `getAnimations()` reads the instant of the tick.

## Tests

- `scroll-patch-classifier.test.tsx` (react): rows of 40 in a view of 100 that take no pointer: a wheel of 5 twice is two eligible
  frames and no misprediction; one of 25 that brings the fourth row in is a `Membership`; rows with a hover style, or a
  `pointerenter` listener, and the pointer at 38 crossing into the next row is an eligible frame for each kind of rows (a pointer that did not
  move is not asked: no `Hover`), and a wheel after a pointer move that no frame has shown is a `Hover` and `hoverOnly`; a pointer that stays in its row is not a hover
  change; a hundred wheels of 5 build no row again (`rowsRebuilt` 0) and hold the frame for no `Region`; nothing is counted with the classifier off; the boxes, what is under a point and the
  picture after each of seven wheel events are equal with it on and off, for the four kinds of rows.
  gpui `window/scroll_patch_tests.rs`: each reason on a list of retained rows (a fraction, a row coming in, a row leaving, a pointer
  that stays and one that crosses, no overscan for the region and its edge, rows that are not relocatable, a root inside a row that was
  built, the owner's gate, no owner, a screen reader, another view notified, the focus), a pointer that moves (`Hover`, and `hoverOnly` when
  nothing else holds the frame) and one that stays, whichever row it crosses, `mispredicted` zero, nothing counted when off, and the scene after four wheel
  events equal with the classifier on and off. Native `events/dispatcher.rs`: a wheel tick leaves the chain the hover observed as it was.
  `hover-after-scroll.test.tsx` (react): [scroll.md](scroll.md#the-hover-under-a-still-pointer).
- `scroll-patch-translate.test.tsx` (react): a virtual list with no scrollbar and rows narrower than it, wheeled by fractions of a row with the
  pointer in the gutter: some frames are translates (`patched` above 0, none mispredicted, `eligible` is `patched` plus `applyDeclines`) and
  the picture, the boxes of the rows, what is under four points and the cursor after every wheel equal the same wheels with
  `setScrollPatchEnabled(false)`; the pointer in a row that has a hover style, kept and then crossed into the next; a commit between the
  wheels is a whole frame (`Edited`) and a translate again after it, equal to the control; a read of the box of a row after a translate
  says it moved without drawing. gpui `window/scroll_patch_tests.rs`: the frames of fractions of a row are the frames built whole (the
  scene with its draw orders, the operations, every hitbox by value, the hit test), also with a root nested in each row, interleaved with
  frames built whole, and with the pointer in a row; a translate that cannot be made declines (`Hitboxes`) and the frame is the one built
  whole; `Thumb` said by the owner; the verifier passes a translate and calls a difference in the registries a mismatch.
- `scroll-patch-thumb.test.tsx` (react): a virtual list with the scrollbar the system draws, wheeled by pixels and fractions of a row: some frames are
  translates, none mispredicted, no `Thumb` after the wheel that shows the bar, and the picture after each wheel (the thumb is in it) equals the
  same wheels with the translate off; 70 ticks of a pixel at a vsync each (1.1 s) then the second of the hold after the last, and the fade, equal
  the control at every step, which pins that a translated frame starts the hold again (it fails if `move_thumb` leaves `last_active` alone); the
  first wheel after the fade is `Thumb.appear` and drawn whole, and the wheel after it is a translate again; wheels while the bar fades equal the
  control. Under the verifier the translates of the first case are compared with the frame built whole and 0 mismatches are asserted.
  gpui `window/scroll_patch_tests.rs`: a list with a bar whose thumb the test moves (`Bar`): the frames of nine wheels with the thumb are the frames
  built whole (the scene with the thumb's quad, the operations, the hitboxes), the bar is told once for each frame that moved the rows, each cause
  (`alpha`, `size`, `track`, and `appear` for a bar not painted) holds only its own and draws whole without telling the bar, a thumb painted under a
  rotation is `track`, an operation that is not the thumb's quad declines (`applyDeclines.Thumb`) before anything is written, the verifier passes a
  moved thumb and calls one that was put elsewhere than the bar paints it a mismatch.
  A scroll that brings the thumb back to where the frame shown painted it moves it back (`brings_the_thumb_back_to_where_the_frame_shown_painted_it`: it
  fails when `plan` compares against the whole frame's thumb), and `scroll-patch-thumb.test.tsx` has the same after a fade: the wheel that shows the bar is
  drawn whole, then 0 and back, with the picture of the control at each step.
- `scroll-patch-observers.test.tsx` (react): an `IntersectionObserver` with thresholds on the third row of a short list, wheeled by 5 px in steps and back, is told the
  entries of the control with the translate off, in frames that are translates (`patched` at least 6; it fails without the sweep after a translate). `onLayout` and
  `ResizeObserver` have nothing to read in a translate (no size changes) and an `auto` element cannot change its answer by a scroll that a recording of a row allows, so
  they have no case.
- `scroll-patch-clock.test.tsx` also has the tick of a caret after a translate: with no wheel event in its draw it is a patch (`patchedFrames` goes up), where it declined `PendingView`
  with the list's view left queued. gpui `window/scroll_patch_tests.rs`: `a_translate_takes_the_view_the_scroll_notified_off_the_queue` (fails without the take).
- Native `retain.rs`: `sources_changed` (what the scroll gate asks of the sources) is false for a frame that only time and a hover chain moved, and true for a press (the
  active chain), the focus, a selection, a measurement, a link, a command, a relevance, a hover restyled by paint, a custom element, a scroller that is no list and a
  frame never built. There is no react test of the gate itself: a press and a double click are declined by the other checks too (the notify of another view, the
  tree), and the keyboard does not select the text of the page, so no input of the test renderer changes only these sources; the translate tests passing (`patched` above 0) show
  the gate does not decline what it should not.
- `scroll-patch-clock.test.tsx` (react): a wheel in the draw of a tick (a transition of a box beside the list, the blink of the caret of an input beside it) is
  a whole frame, `reasons.Clock` counts them, the picture after each step and the `transitionend` are those of the control with the translate off, and the
  translates resume once the transition has ended. gpui `window/scroll_patch_tests.rs`: a `request_tick` in the draw of a wheel is `Clock` and the next wheel
  without one is a translate; the owner's `Clock` is the only reason.
- Transforms in three dimensions patch every tick with no decline of either kind (`getPatchCounters`): `transform-css-patch.test.tsx` for a transition of `rotateY` under a perspective, an animation of 3D lists that do not pair, of the depth of `transform-origin` around a rotation, and of the `perspective` and `perspective-origin` of the parent; `motion-transform.test.tsx` for a Motion tween of `rotateY` whose card hides the face that turns away on the patched ticks (`faces_away` is published with the box, not compared by the tape; [paint-and-transforms.md](paint-and-transforms.md#retention-and-patched-ticks)).
- `animation-frame-work.test.tsx`: at 500 and 5000 nodes every loop kind (keyframes colour, native `motion` colour, colour
  transition, svg stroke dash, `motion` and keyframes opacity, the colour loop of a relative box with and without a `z-index`, loops
  beside an `<input>`, `textarea`, focused input, selection, `<code-block>`, `<markdown>` and `<diff>`, loops under `relative`,
  `absolute` and `opacity < 1` wrappers and on absolute elements, beside an `<svg>` of no area or waiting for a job) does the same
  work per tick (elements built, prepainted, painted, primitives, retained and layout counters equal) with `patchedFrames` equal to
  the ticks, also with a screen reader on, and the picture equals the frame built whole at the same instant and patching off.
  Hover and a React commit draw a full frame and patching resumes; `animationiteration` comes once per iteration and `currentTime`
  moves per tick across 300 patched ticks; loops through exactly 1 and exactly 0 patch every tick. A `width` loop is drawn whole
  and says `LayoutAnimation`; a fixed text counts `Excluded:fixed`; a loop on an element that holds an absolute box against an outside
  block counts `Escapes`; each refusal on a page with no unit; the containing block moved by a click mid-loop is followed. The
  focused input is built 0 times across 20 ticks within a phase and once across a change of phase; one scrolled out of its scroller
  asks for no frame in 2 s of clock, takes the text typed there and blinks again when scrolled back. A loop beside 400 resting
  `motion.div`s syncs one motion a tick (401 after a resize, then one again), one bound to a colour beside 400 resting values samples
  one value a tick, a colour loop beside 120 boxes in view works out the orders of the loop alone. Motion-value cases: tween,
  spring and paused-then-played tween equal the frame built whole up to the tick the value stops being a source; a write to a
  scroller's colour or to a width is drawn whole. The tests that screenshot between ticks look at every third tick, since the tick
  after a screenshot is whole.
- `scroll-patch-hover-transition.test.tsx` (react, plain and under `GPUIX_RETAIN_VERIFY=1`): rows of a `<virtual-list>` with Tailwind's `transition-colors` (v3 and v4 shapes). The hover on a row is a
  patched frame, each tick of its run is one, and each of four wheel steps in the run is a translate (`reasons.Clock` 0, no whole frame, no apply decline, the row built again each time). One script (hover, ticks, wheel steps, the pointer across rows
  between steps, a run that ends in the scroll) shows the same picture at every step with patching off and with the translate off, and the `transitionrun`/`transitionend` of each row at each step are the same; every wheel step of it but the two after a crossing
  is a translate. A row built again twice and with ticks between has its box each time. A transition beside the list still holds the translate. `retain.rs`: `running_rows`, and the key of a row built again between two frames. gpui
  `window/scroll_patch_tests.rs`: a row the owner names is built again where it is put and the others are moved, in each of several steps, and none when the owner names none.
- `layout-idle-patches.test.tsx` (react) and the solid file of the same name: a looping opacity animation beside a box with no `layout`,
  `layout`, `layout="position"` or `layout="size"` (200 bars of 80 by 4 pixels, the page where nothing can be skipped) has 150 of 150
  ticks patched and none whole while the box rests, 30 of 30 whole while a 1 s glide runs (the box a half of the way at 30 ticks, and
  `onLayoutAnimationStart` once), and the ticks patch again once `onLayoutAnimationComplete` has been sent (at most 3 whole of 150); a glide
  after it starts from where the box is shown, also when it retargets one half way. Red before #117 for the three `layout` variants (150 whole, `NoFrame`). `retain.rs`: a layout box leaves a tick alone, `Gliding` says no, a page with a loop and
  nothing to skip is recorded at every frame; `layout_flip.rs`: `needs_frames` from the commit that moved a box until its events are
  sent, and for a box with `dragOffset` only while it is held or its values were written. `examples/layout-idle.perf.test.tsx` (`bun run test:perf:layout-idle`) is the guard; its `drag` variant is patched at every tick of the loop, and whole at every tick while the box is held (0 of 150 patched), patched again after the release.
- `layout-drag-patches.test.tsx` (react): a `Reorder.Item` beside a loop over 200 bars: 150 of 150 ticks patched before the press, none patched while it is held (also between moves), the glide back whole, patched again after; the picture, the boxes, the text and the accessibility tree equal a build at the press, a move, ticks while held, the release, the glide and the rest, also under `GPUIX_RETAIN_VERIFY=1`.
- `offscreen-animation-work.test.tsx`: 200 cards with a stroke loop on a small and on a more than 4 KB `<svg>`, below the window
  and clipped; iterations and ends of five loops of other lengths come at the ticks of a shown one; a card scrolled into view has
  the pixels of a build with retention off; the dormant-tick, wake and skipped-content counts above. "A native spring that nobody sees" and "a spring
  motion value that nobody sees" (culled and skipped places; 20 cards): completion in the tick it has in view with at most two
  dormant ticks and at most one painted frame, none at all with no listener, a tick a frame with a `change` listener, the value of
  the current instant when revealed mid-run, a follower of a loop sampled each tick. "A frame built whole by a hover beside native
  motions that rest" (1 motion synced, 2 with a `whileHover`) and "the rows of a virtual list built beside native motions that
  rest" (the rows sync their own motions, not the page's). Runs on the debug addon (it used to abort at its first motion case).
- `retained-opacity-states.test.tsx` (36 cases): one card of a replaying page goes between 1 and 0.5, 0.5 and 1, and 1 and 0 through
  each state style and a React write, with no transition and with `opacity 240ms linear` stepped on the test clock, and equals
  retention off at every step, plain and under `GPUIX_RETAIN_VERIFY=1`.
- `content-visibility.test.tsx`, `content-visibility-auto.test.tsx`: skipped loops draw nothing over 60 ticks (the `auto` ones wait
  200 ticks, since the scrollbar fades and draws after a scroll); the culled-transition test pins `transitionend` coming.
  The skipped pages sync no motion over a hover (`motionsSynced` 0), a forced read of one card syncs at most 2 (4 under the
  verifier, which runs the pass twice), and "animations in auto content that is near but clipped away by an overflow hidden scroller"
  pins that content scrolled out above the clip, below it from the start and pushed out below it costs what an empty page does.
- gpui `window/patch_tests.rs`: a page of 10 and of 1000 static retained roots beside one patchable root whose colour moves does the
  same work (patch counters, zero replays and builds), the patched scene equals the frame built whole, also in a scrolled scroller,
  with the accessibility tree on, and with the pointer on a hitbox in the root; each decline reason; a tick that changes no
  operation presents nothing; a wrong patch is a mismatch under the verifier; lifted roots alone, between lifted boxes, positioned in
  their parent, and in a root that a frame replays; a lifted unit patched at 0.5, 1, 0, 0.25, 0, 1, 0.5 keeps the operations of
  every frame; a unit that holds the focused element; eight holders registered and repainted in place, with the verifier, a
  scroller, replay and hover over them, an absolute root under each holder with the block moving between ticks, and one that
  escapes the clip around it;
  `a_tick_that_changes_one_root_costs_the_same_whatever_the_page_holds` (`bounds_inserts` 10 for 5 ticks of the unit on 10 and on
  1000 rows).
- gpui `scene::tests`: a scene made again with other colours is the scene painted so (groups, a layer and glyphs included, with no
  order worked out); after something moved it is the scene painted so; a rebuild twice, and an insert after one.
  `cargo test -p gpui --lib --features test-support scene:: patch`: 92 passed.
- `events/hover_paint.rs` unit tests: a colour, a shadow colour, an opacity that stays a layer, every border colour spelling and
  a background are paint; a border width or style, a layout property, a font, a transform, a cursor, a gradient, a custom
  property, a shadow that moves or appears, an opacity that crosses 1, a change of an opacity or of a shadow that a list names (`all`,
  `opacity`, `box-shadow`, a `var()` list) and a `transition*` property the hover sets are not, and a hover of colours is under any list (a
  list of colours, `all`, Tailwind's bare `transition`, one that names none of what changes, an unknown one); a colour that appears or goes is not
  (a background, a text, a border, a shadow, an outline); a colour a transition below inherits (any list below);
  what might lift (no transition list does: `can_run_a_lift` says a list could run an opacity or a transform, and `Retain` asks of what runs); `motion::transitions_start_only_colours` (per list and per changed property) and `motion::transitions_only_colours` and `Retain::land_patch` (what a patch found running
  is what ticks build again, and only the transition bit is taken). `events/dispatcher.rs`:
  what a hover change names (a colour, an entered parent, `whileHover`, a group, `hasHover`), and what `dispatch` hands out as `paint` and as `restyle` (a layout hover, a press beside a paint one, an inline span).
- react `hover-transition-patch.test.tsx`: a row with `transition: background-color 200ms` (and one with `color` and `background-color`) and a
  hover background is a patched frame, none built whole and `sceneRebuilds` 0 (the test window draws the first tick of the run in the
  step of the hover, so the hover is 1 or 2), 12 patched ticks for the 192 ms before the end, one for the tick that ends it, none after, and
  the same on the leave; `transitionrun` fires with the hover and `transitionend` at 208 ms and not at 192; the picture at the hover, 6, 12 and
  20 ticks into the run and into the leave is what patching off draws, and the picture at 6 is neither of the ends (also under the verifier,
  with 0 mismatches); `all` and `opacity` leave the hover a frame built whole; a colour a child with a transition inherits is a patched hover
  (the engine starts a colour transition from the element's own change, not from an inherited one) that shows what patching off shows.
- react `hover-transition-tailwind.test.tsx`: Tailwind's `transition-colors` (v4 with `var()` duration and timing, as inline style and from
  a stylesheet, and v3) on a row with a hover that changes the colour and the background is a patched hover, 12 patched ticks, one that
  ends it, none after, and the same on the leave, with a row that holds an `<svg>` icon painted with `currentColor`, an icon with the
  list on itself, and an icon whose shape has `transition: fill` that a commit changes under the run; `transitionrun` and
  `transitionend` fire at 0 and 208 ms; the pictures at seven instants are what patching off draws (also under the verifier, with 0
  mismatches); v4's compiled stylesheet (`@layer theme` on `:root, :host`, `var()` colours, `&:hover` in `@media (hover: hover)`, `var(--tw-duration, ...)`)
  is a patched hover with patched ticks; a gradient whose `--tw-gradient-from` the hover changes, a list with `all`, a hover that sets
  `--x` and a colour that resolves to transparent are frames built whole that show the same.
- react `hover-transition-child-patch.test.tsx`: a row with a paint hover that holds a child with Tailwind's bare `transition` is a patched hover and leave (also
  onto the child), none built whole; a commit that starts a run of an opacity, or of a transform, on the child is a frame built whole, the tick after it too, and
  then each tick of the run is a patch (the child is a unit); the picture at each instant of the run, of a hover of the row in it and of the commit that takes
  it back is what patching off draws (also under the verifier, with 0 mismatches), and the row's hover after the run is a patch. `retain.rs`:
  `a_root_is_no_patch_root_while_a_run_that_lifts_is_current_in_it` (a run that lifts refuses the root from the frame after the one that built it until the frame after the one
  that ends it; a run of a colour does not), and the scan's `can_run_a_lift`.
- react `hover-positioned-patch.test.tsx`: a `relative` card with an `absolute` badge (and variants: `zIndex: 0`, a colour transition, a nested context holding a `z-index: 5` box) is a patched frame for every hover, leave and overlap of the walk, and its pictures are those of patching off, of the same cards at `z-index: 0`, and of the build before it (`GHIA_SHOT_HASHES`); a badge at `z-index` 1 or -1, one with a hover, focus or `transition: all` that can give it one, and a card with a focus `z-index` are refused and show the same pictures.
- react `hover-patch.test.tsx`: a paint-only hover, one that changes the padding and one that a `pointerenter` listener hears,
  over a virtual list and a plain column, cross the rows and back: the picture, the boxes, what is under the pointer and the cursor
  are what patching off draws (also under the verifier, with 0 mismatches), a tick is asked for by the first and the third (the
  listener hears the same events as with patching off), and not by the padding hover; the paint hover is a patched frame for each crossing in a column and a list, none built whole, with
  `sceneRebuilds` at most 1 and `inPlacePrimitives` above 0; a `:has(:hover)` ancestor too big to be a root is `Hover` and a frame
  built whole, in a root it is patched; a group is a frame built whole, however small.
- gpui `window/hover_patch_tests.rs`: a row recorded to be put elsewhere is patched where it was recorded and paints what the frame
  built whole paints, two rows write in place, a row a frame built whole put elsewhere than it was recorded is patched in its region (and a row built
  where it stands after a scroll is), also when a translate follows it, except one with a scroller that the user scrolls or that has scrolled, which is declined as `Relocated`, a patched row keeps a scroll from putting back the paint before; `scene::tests`:
  operations are told apart by their fields and a `Replaced` marker is the same whatever its `derived`.
- `retain.rs` unit tests, hover: a hover is no source of a tick; the outermost root that holds a hover is the patch root and holds
  what is in it; a skipped page hides the roots in it; an element no root holds is `Unpatchable::Hover`; a root found unfit blocks the
  roots in it all the same; a frame after a patch builds the roots it repainted; a frame takes the restyled elements.
- `retain.rs` unit tests: the unit choice (outermost, paint-only, size cap, exclusion, scroll, lift, absolute, nothing skipped
  inside), the preview (each decline, dormant, no effect on the next frame), the capturing tape, a patched tick and a tick declined
  after its clocks stepped under the verifier, each refusal and its key, an absolute element and one holding a box against it are
  units, the record made on the other side of a run, a blinking element is a unit unless a layout animation also runs, a caret is
  touched by the tick of its phase and no other, a bound element is touched when due and not otherwise, motion under no box, an
  `<svg>` waiting for its raster, an `<svg>` too big to raster at rest is a unit. `bindings.rs`: `binding_due` across a run, its
  end, a write, a transform, a control and an unparsable binding; `demand`; `advance_dormant` leaving the last frame's findings.
  `svg_paint.rs`: `unsettled`, the in-paint key, the culled note.

Run with `GPUIX_RETAIN_VERIFY=1` as well. Counters and the verifier are in [testing.md](testing.md).
