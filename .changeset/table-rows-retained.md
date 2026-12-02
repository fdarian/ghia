---
"@ghia/native": patch
---

A row and a row group of a table with `border-collapse: separate` are retained roots and hover patch roots: a `tr:hover { background-color }` is a patched frame (and each tick of a `transition-colors` run is), and a frame built whole replays the rows that did not change. A row is never a box root or an anchor, since the table algorithm decides its box: a cell that grows moves the rows after it in a frame built whole. Tables with collapsed borders (Tailwind's preflight) are still built whole
