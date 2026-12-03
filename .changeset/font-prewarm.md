---
"@ghia/native": patch
---

macOS: the default font (`.SystemUIFont`, what a page without `font-family` draws in) is resolved at weights 400, 500, 600 and 700 on a thread that starts before AppKit launches, so the first frame finds the faces in the text system's cache instead of loading them through CoreText on the main thread. Nothing is rasterised.
