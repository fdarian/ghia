---
"@ghia/native": patch
---

macOS: the background of `<body>` or `<html>` (the canvas) is painted under the whole root stacking context, as CSS paints it, so a descendant with a negative `z-index` shows above it. The negative-`z-index` box was hidden behind the canvas since the root stacking context moved to an anonymous box around `<html>`; `<html>` now paints only its own box, and the canvas colour and layers are painted by that box.
