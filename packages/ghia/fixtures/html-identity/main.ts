// `ownerDocument` needs the document the runtime registered, which a second copy of @ghia/native leaves unset.
console.log(`IDENTITY_INLINED ${(Reflect.get(globalThis, "__inlined") as string[]).length}`)
console.log(`IDENTITY_OWNER ${String(document.body.ownerDocument === document)}`)
