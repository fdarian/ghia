---
"ghia": patch
---

`ghia dev` is a dev origin for the app and its plugins: `fetch("/path")` (any URL on the origin of `location`) is answered by the Vite dev server's middlewares in the process, with no port, and the custom events a plugin sends with `server.ws.send` reach `import.meta.hot.on`, while `import.meta.hot.send` reaches `server.ws.on`. Other origins use the real `fetch`.
