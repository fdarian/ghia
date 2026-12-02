const hello = await fetch("/hello?a=1")
console.log(`FETCH_HELLO ${hello.status} ${await hello.text()}`)
const missing = await fetch("/missing")
console.log(`FETCH_MISSING ${missing.status}`)

import.meta.hot?.on("pong-from-plugin", (data) => {
  console.log(`APP_RECEIVED ${JSON.stringify(data)}`)
})
import.meta.hot?.send("ping-from-app", { n: 1 })
import.meta.hot?.send("pre-ping", { n: 2 })
