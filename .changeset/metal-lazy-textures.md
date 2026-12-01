---
"@ghia/native": patch
---

macOS: a window opens faster on a cold Metal shader cache (the first launch after an install or a macOS update). It builds the pipelines for its first frame (quads, plain quads, glyphs, images and the resample pass) together on threads of its own, and the pipelines for paths, shadows, underlines, surfaces and the effect passes when first used and in the background from the moment its device is set up, instead of all 24 in series at creation; the path intermediate texture is made by the first frame that draws a path, so a window that paints none of these holds less GPU memory
