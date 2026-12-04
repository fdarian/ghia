---
"@ghia/native": patch
---

macOS: a hover over a row that is a patch root in a scroller (the document or a `div`) is a patch again when the boxes between the row and the scroller paint no clip, stacking context or lift of their own: those boxes are built and not recorded to be moved, so the rows are the roots that move, as for a box too big to move. A sidebar of 60 rows beside a long page built 124 elements for a hover and builds 8. A box that clips or forms a context stays one root, and a hover inside it is still drawn whole.
