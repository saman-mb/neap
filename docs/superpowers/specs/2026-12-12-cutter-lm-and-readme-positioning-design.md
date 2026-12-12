# cutter-lm publish + README positioning

## Intent

Sell a two-repo story without merging codebases:

- **neap** — run a small local model under a hard action contract on phones, Pis, and low-memory devices.
- **cutter-lm** (today’s local `mlx-forge`) — on Apple Silicon, fine-tune a specialist small model for a narrow task set, then ship weights for on-device use.

Audience: mobile developers and local-AI enthusiasts who want tiny models that do a few jobs well, not frontier generalists.

## Why this shape

`mlx-forge` is taken on PyPI and GitHub (including near-identical “Mac LoRA → phone” products). Chosen name: **cutter-lm** — a cutter is a small craft for local waters and a tool that cuts to shape; frontier models are the ocean liner.

Repos stay separate (Rust runtime vs Python/MLX train stack). Cross-link hard in both READMEs.

## Goals

- Public `saman-mb/cutter-lm` with license, CI, badges, and a parchment-style hero matching neap’s art family.
- Rename package/CLI/docs from `mlx-forge` → `cutter-lm`.
- Rewrite both README leads so a mobile/local-AI reader lands on the specialist story in the first screen.
- Fix stale `neap = "0.1"` install pin to current minor.

## Non-goals

- Merging the repos or sharing a monorepo.
- Building FFI bindings, shipping trained weights, or changing neap/cutter-lm runtime behavior.
- Matching the existing PyPI `mlx-forge` API.

## Anti-goals

- Sounding like a general fine-tuning studio competing with the PyPI `mlx-forge`.
- Marketing fluff that fights neap’s plain declarative voice.

## Constraints

- neap voice: short declarative sentences, sentence case, no hype, no emoji.
- cutter-lm voice: same house tone; specialist vs frontier made explicit once, then concrete.
- Hero art: ComfyUI local pipeline; 1600×800; etched parchment aesthetic sibling to `assets/hero.png`.
- License for cutter-lm: MIT OR Apache-2.0 (match neap).
- Do not publish secrets; keep `artifacts/` gitignored.

## Approaches considered

1. **Merge into neap monorepo** — one brand, mixed Rust/Python audience, heavier install story. Rejected: user chose separate.
2. **Keep `mlx-forge` name** — rejected: hard PyPI/GitHub clash.
3. **Separate repos + shared story (chosen)** — rename to `cutter-lm`, publish, cross-link, improve both READMEs.

## Design

### cutter-lm repo

- Rename local project: directory may stay until move; GitHub remote `saman-mb/cutter-lm`; `pyproject.toml` name/scripts `cutter-lm` → entrypoint module paths updated as needed for import/CLI.
- Add `LICENSE-MIT` + `LICENSE-APACHE`, `assets/hero.png`, `.github/workflows/ci.yml` (`uv sync` + `pytest`).
- README structure: hero → badges → one-line epigraph → specialist pitch → “pairs with neap” → quickstart (keep Nori pipeline) → architecture bullets → link to neap.
- Badges: CI, license, Python version, macOS/Apple Silicon.

### neap README

- Keep hero + existing badges.
- Rewrite opening so mobile/Pi/local-AI readers see themselves first; keep technical contract facts.
- Add a short “Train the specialist” pointer to `cutter-lm`.
- Bump install example to `neap = "0.2"`.

### Art

- Generate cutter-lm hero via Comfy (etched ink on parchment; small cutter under sail or blade/craft motif; no neon, no 3D gloss).
- Show image in chat for approval before committing.

## Builder calls

- CLI module path: keep `core/` package layout; change distribution name and console script only unless imports hardcode `mlx-forge`.
- GitHub description: “Fine-tune small specialist models on Apple Silicon for phones and other low-memory devices.”
