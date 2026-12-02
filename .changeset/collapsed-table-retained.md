---
"@ghia/native": minor
---

A table with `border-collapse: collapse` (Tailwind's preflight sets it on every table) keeps its unchanged parts between frames as a table with separate borders does. A `tr:hover` that changes a background and the ticks of a background transition on a row are patched frames, and a frame built whole replays the rows that did not change. The table keeps what it resolved for its cells, builds the cells whose border widths changed with the rows around them, and a hover, a commit or a transition that changes a border of one of its parts, or the text colour that its borders follow (`currentColor`), is a frame built whole, since the table paints the borders.
