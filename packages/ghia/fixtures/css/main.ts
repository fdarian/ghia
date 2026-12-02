import "./app.css"
import classes from "./card.module.css"
import { importedStyles } from "@ghia/native/testing"

console.log("CSS_ENTRY_RUN")
console.log(`CSS_CLASSES ${JSON.stringify(classes)}`)

let last = ""
function report() {
  const snapshot = JSON.stringify(importedStyles())
  if (snapshot === last) return
  last = snapshot
  console.log(`CSS_STYLES ${snapshot}`)
}
report()

// Only a dev run keeps going: HMR changes the sheets without running the entry again.
if (import.meta.hot) {
  const timer = setInterval(report, 50)
  import.meta.hot.dispose(() => clearInterval(timer))
}
