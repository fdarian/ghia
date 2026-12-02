---
"@ghia/native": patch
---

Wheel scrolling an ordinary `overflow: auto` page (a card feed, a settings list with checkboxes, a chat) is a translate per tick, as a list's is: the dividers and backgrounds no root holds move with the content instead of making the tick a whole frame, cards with inline buttons and rows with checkboxes or radios are culled like any other, a row is recorded once for its whole trip through the overscan instead of again at every reveal, and a translate costs per root it moves, not per entry of the window (a 1000-message chat tick went from 227M to 11M instructions)
