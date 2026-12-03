---
"@ghia/native": patch
"@ghia/solid": patch
"@ghia/react": patch
---

The Solid host no longer allocates on a style set without motion values or on mounting an element without props or listeners. `ListenerSink` (exported from `@ghia/native/host` for adapters) no longer carries `elementId`: `ElementListeners.attach` takes it as a second argument, so one sink per root is shared by all its elements.
