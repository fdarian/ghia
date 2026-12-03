---
"@ghia/native": patch
---

macOS: a wheel tick over the document (a page whose content is a child of `<body>`, scrolled through `<html>`) is drawn as a `div` scroller's is, by moving what the cards recorded and building the cards that come into view, and not as a whole frame: a feed of 150 cards went from 90 M instructions a tick to 2.5 M, and sticky section headers work as in a `div` scroller. The root stacking context is an anonymous box around `<html>`, so `<html>` forms one only as its own style does; `<body>`, which holds a page that reaches far past it, is no root and the boxes below it are. A page with a gradient or image on `<html>` or `<body>`, or a `position: fixed` box, is still drawn whole. A root that holds a looping animation in a scroller (the document or a `div`) is no longer kept to be moved past the window, so a loop that is offscreen is dormant again and does not make every frame build its card.
