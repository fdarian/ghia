---
"@ghia/native": patch
---

macOS: a hover that changes only colours is a patched frame under any `transition` list. A transition starts only for a property whose computed value changed and which the list names, so Tailwind's bare `transition` (colours, `opacity`, `box-shadow`, `transform`, `filter`...) and `all` on an element whose hover sets a background or text colour start a transition of that colour alone, as in a browser (`transitionrun` and `transitionend` fire once, for `background-color`), and a patch runs it; before, such a row was built whole. A list that names none of what the hover changes starts nothing and is patched with no ticks after it. A hover that changes an opacity or the colour of a shadow that the list names (`all`, `opacity`, `box-shadow`, a `var()` list) is still a frame built whole. An element that inherits a changed `color` no longer makes the hover whole when it declares a transition that names more than colours.
