---
"@ghia/native": patch
---

macOS: a row whose hover only paints is a patch root when it holds a child with Tailwind's bare `transition` (or `transition: all`), as nearly every row of a Tailwind UI does. A transition list that names an opacity, a transform or a filter lifts nothing by itself; only a run of one that is current does, so the row is refused as a patch root while such a run is current in it (a commit starts one) and is one again after it ends, and the child keeps being a unit of its own run, patched tick by tick. The frame that starts the run and the tick after it are built whole.
