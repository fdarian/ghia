/** Importing this registers the React adapter as the document's node factory, and nothing else: `react()` has `ghia` load it before any script reads the document. */
import "./reconciler/pre-render-document.js"
