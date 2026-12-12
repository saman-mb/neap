# cutter-lm publish + README positioning Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Publish renamed `cutter-lm`, give both READMEs a specialist/local-device pitch, and cross-link neap ↔ cutter-lm.

**Architecture:** Two public repos; shared story only in docs. Rename Python package/CLI; add license, CI, Comfy hero; rewrite README leads without changing library behavior.

**Tech Stack:** GitHub (`gh`), uv/pytest CI, ComfyUI for hero art, Markdown READMEs.

**Spec:** [docs/superpowers/specs/2026-12-12-cutter-lm-and-readme-positioning-design.md](../specs/2026-12-12-cutter-lm-and-readme-positioning-design.md)

## Global Constraints

- Name is `cutter-lm` everywhere public (repo, PyPI-facing package name, CLI).
- neap house voice; no emoji/hype.
- License MIT OR Apache-2.0 for cutter-lm.
- Commit and push when due diligence is done (per `~/AGENTS.md`).
- Do not force-push; do not publish `artifacts/`.

## Review Focus

- Console script and `pyproject.toml` name no longer say `mlx-forge`.
- README cross-links use the live `https://github.com/saman-mb/cutter-lm` URL.
- Hero is 1600×800-class and readable at GitHub README width.
- CI badge URL matches the workflow filename that exists.
- neap install pin shows `0.2`, not `0.1`.

---

### Task 1: Rename local package to cutter-lm

**Files:**
- Modify: `/Users/saman/dev/mlx-forge/pyproject.toml`
- Modify: any `mlx-forge` / `mlx_forge` string in `/Users/saman/dev/mlx-forge/core/`, `Makefile`, `Dockerfile`, `docker-compose.yml`, `projects/`
- Create: `/Users/saman/dev/mlx-forge/LICENSE-MIT`, `/Users/saman/dev/mlx-forge/LICENSE-APACHE` (copy from neap)

**Interfaces:**
- Produces: distribution name `cutter-lm`; console script `cutter-lm = "core.cli:main"` (keep `core.cli:main` unless file requires rename)

- [ ] **Step 1: Inventory renames**

Run: `rg -n 'mlx-forge|mlx_forge|MLX Forge|mlx forge' /Users/saman/dev/mlx-forge --glob '!.venv/**' --glob '!.git/**'`
Expected: list of files to edit

- [ ] **Step 2: Update `pyproject.toml` name, description, scripts**

Set `name = "cutter-lm"`, description to the specialist pitch from the spec, script key `cutter-lm`.

- [ ] **Step 3: Replace user-facing strings in Makefile/README/Docker/docs comments**

Keep import path `core.*` unless something imports `mlx_forge`.

- [ ] **Step 4: Copy licenses from neap**

```bash
cp /Users/saman/dev/oneturn/LICENSE-MIT /Users/saman/dev/mlx-forge/LICENSE-MIT
cp /Users/saman/dev/oneturn/LICENSE-APACHE /Users/saman/dev/mlx-forge/LICENSE-APACHE
```

- [ ] **Step 5: Run tests**

Run: `cd /Users/saman/dev/mlx-forge && uv run pytest -q`
Expected: PASS (or same pre-existing failures noted)

- [ ] **Step 6: Commit on local main**

```bash
git add -A && git commit -m "$(cat <<'EOF'
chore: rename project to cutter-lm

EOF
)"
```

---

### Task 2: Hero art via Comfy

**Files:**
- Create: `/Users/saman/dev/mlx-forge/assets/hero.png`

- [ ] **Step 1: Confirm local Comfy with `server_info`**

- [ ] **Step 2: Generate parchment etched hero (cutter craft / cutting-to-shape motif), ~1600×800**

Use local Comfy template/`generate_image`; match neap’s ink-on-paper look. Show the image in chat.

- [ ] **Step 3: Wait for visual OK; save approved file to `assets/hero.png`**

- [ ] **Step 4: Commit**

```bash
git add assets/hero.png && git commit -m "$(cat <<'EOF'
docs: add cutter-lm hero art

EOF
)"
```

---

### Task 3: cutter-lm README + CI

**Files:**
- Modify: `/Users/saman/dev/mlx-forge/README.md`
- Create: `/Users/saman/dev/mlx-forge/.github/workflows/ci.yml`
- Create: `/Users/saman/dev/mlx-forge/assets/` if missing

- [ ] **Step 1: Write CI workflow**

`ci.yml`: checkout, setup-uv, `uv sync --extra dev`, `uv run pytest`.

- [ ] **Step 2: Rewrite README lead**

Hero, badges (ci, license, python, macos), epigraph, specialist pitch, link to neap, keep quickstart/architecture body updated for new name.

- [ ] **Step 3: Commit**

```bash
git commit -m "$(cat <<'EOF'
docs: specialist README, badges, and CI for cutter-lm

EOF
)"
```

---

### Task 4: Publish `saman-mb/cutter-lm`

- [ ] **Step 1: Create public GitHub repo and push**

```bash
cd /Users/saman/dev/mlx-forge
gh repo create saman-mb/cutter-lm --public --source=. --remote=origin --push --description "Fine-tune small specialist models on Apple Silicon for phones and other low-memory devices."
```

If remote already partially set, `git remote add origin` then push `-u`.

- [ ] **Step 2: Confirm GitHub README renders and CI starts**

---

### Task 5: neap README positioning + cross-link

**Files:**
- Modify: `/Users/saman/dev/oneturn/README.md`

- [ ] **Step 1: Rewrite opening pitch for mobile/Pi/local-AI readers; keep contract bullets**

- [ ] **Step 2: Add “Train the specialist” section linking to cutter-lm**

- [ ] **Step 3: Fix install pin to `neap = "0.2"`**

- [ ] **Step 4: Commit and push neap**

```bash
git add README.md docs/superpowers/specs/2026-12-12-cutter-lm-and-readme-positioning-design.md docs/superpowers/plans/2026-12-12-cutter-lm-and-readme-positioning.md
git commit -m "$(cat <<'EOF'
docs: position neap for local specialists and link cutter-lm

EOF
)"
git push
```
