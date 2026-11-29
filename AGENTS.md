# neap — notes for agents

neap is a Rust library for letting an app that is short on memory, battery, or budget put a small local model to work. Read the README first; it is the tone the rest of the repo keeps.

## Voice

Write the way the docs already write: short declarative sentences, plain words, sentence case, no hype. Say what a thing does, not what it aspires to do. Code identifiers stay in backticks. No emoji, no marketing adjectives, no exclamation marks.

## Diagrams

Diagrams are hand-authored SVG in `assets/`, in the house style of `assets/architecture.svg`. The current set: `architecture.svg` (one turn through the session) and `integration-desktop.svg`, `integration-ios.svg`, `integration-android.svg` (how the core sits inside each kind of app).

House style:

- Canvas 1120 wide, exact `viewBox`, `role="img"` with `aria-labelledby`, a `<title>`, and a `<desc>` that narrates the whole flow.
- Palette: paper `#efe6d4`, box fill `#f8f1e3`, host fill `#e9dcc7`, ink `#2b2520`, muted `#7a6e5c`, light-on-dark `#f6efe1` (titles) and `#d9cdb8` (subs), accent `#a4513c`.
- Type: serif titles 20px (`"Iowan Old Style", "Baskerville", Georgia, serif` stack), monospace subs 11.5px (`"SF Mono", "Menlo", monospace`), italic serif 16px for band names, italic serif 13px for edge and note labels.
- Boxes: 64 tall, `rx="7"`; the title sits 28px from the box top, the sub 48px. Pills: 46 tall, `rx="23"`, stroke-dasharray `4 4`.
- Ownership is the encoding, not decoration: a solid ink box is neap's Rust; a dashed box is the host app's code; a dark filled box is a result the person sees; the rust accent `#a4513c` marks a call crossing the FFI boundary and the one note that deserves the eye (such as "not in this repo yet").
- Edges: 1.5 stroke solid, 1.3 dashed `5 5`, with the ink and accent arrowhead markers from the existing files. Edge labels sit above the line, italic serif, 12–13px. Rightward edges are calls, leftward edges are returns.
- Rows read left to right as a sequence of steps; keep one row per stage of the flow, like the architecture page.

Every diagram embedded in the docs carries its mermaid source in a `<details>` block directly beneath it, and its alt text narrates the full flow, the same words as the `<desc>`. When you change a diagram, change its mermaid twin and its alt text in the same commit. The SVGs are the rendered truth; do not introduce a mermaid build step or a renderer dependency.

## Other conventions

- `cargo test` is the gate; it must pass before any commit that touches `crates/`.
- The crate stays runtime-free: no async runtime, no model runtime, no network in `crates/neap`. Do not add a dependency that breaks that.
- Docs live in `docs/` and link each other by relative path. Art lives in `assets/`.
