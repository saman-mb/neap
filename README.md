# neap

![An etched crescent moon with the word neap coming out of its hollow, above one low wave.](assets/hero.png)

> The moon asks once. The tide answers.

neap is a small Rust library for phones and desktops, named for the smallest tide of the month. It lets a 1.5B to 4B model pick one action from a list your app already wrote, in one packed prompt and one JSON object. A turn that needs the model costs one call. Invalid JSON earns one repair, and then the turn ends.

You keep the model runtime, whether that is MLX, llama.cpp, LiteRT, or Foundation Models. neap never links any of them.

## Try the counter

The counter is a small app in this repo with two actions, `increment` and `answer`, and one number.

```bash
cargo run -p counter -- "add 2"
cargo run -p counter -- reset
```

The first prints `Counter is 2.` The second prints `Reset.` and never touches the model, because `try_fast` answers it before anything is packed. The example scripts the model's reply from the user's text, so it needs no weights and no network.

## Declaring actions

A catalog is TOML or JSON, and `compile` takes either. This is the counter's catalog, with the pipeline and salvage sections left out:

```toml
[persona]
text = "Reply with one JSON object."

[fallback]
text = "I didn't catch that."

[[action]]
name = "increment"
description = "Add to the counter"
risk = "write"
reply = "handler"
fields = [{ name = "step", type = "integer" }]

[[action]]
name = "answer"
description = "Speak when no other action fits"
reply = "model"
fallback = true
fields = [{ name = "reply", type = "string", required = true }]
```

Every action has a short name, a description of 80 characters or fewer, and the fields it may carry. `compile` renders the list as one contract line and keeps it:

```text
Actions: increment{step?} | answer{reply*}. Return ONLY {"action":"<name>", ...}.
```

A question mark means optional and a star means required. `risk` is `read`, `write`, or `ui`. `reply = "handler"` means your code chooses the sentence. `reply = "model"` lets the JSON carry one, and a non-empty reply from `act` replaces it. A `write` action must use a handler, and `compile` rejects a write with `reply = "model"`.

Exactly one action is `fallback = true`. When parsing still fails, the person sees `[fallback].text`, and that action is left for the model to choose.

Errors stop compilation, and warnings come back with the compiled result. The full `catalogs/counter.toml` also carries a small salvage table that renames a stray `response` field and turns `"one"` into `1` before validation.

## Wiring a Host

`Host` has five methods, and only `complete` touches your model. It takes the packed prompt and returns the raw string. The request carries `cache_prefix_bytes`, `max_output_tokens` (320 by default), and `stop` (`}`).

`context` returns this turn's live state as `Block`s, which the packer may trim from the end. `try_fast` sees the user's text before packing and can answer without inference, which is how the counter resets. `act` gets the `ActionCall` and performs it, returning an `Effect` with the sentence to show and any UI hints.

`guard` sees the model's sentence before it is spoken and decides whether to keep it. It accepts by default, runs only when the catalog sets `guard = true`, and is skipped when your `act` reply has already replaced the model's.

`FastCheck` values pushed onto the session run before `try_fast`, and the first one that returns an effect wins. A keyword table or a regex belongs there.

The dynamic prompt budget is 1400 characters by default, with the persona and contract line ahead of it. When a prompt overflows, the packer drops memory first, then the oldest turns, then context blocks from the end, then shortens the user text. The persona and contract line are the stable prefix, and `cache_prefix_bytes` is its UTF-8 length, so a runtime that reuses its KV cache can skip that work on later turns.

## Holding a lock across inference

`start` packs the prompt and returns `Step::NeedModel` without calling the model. That is where your lock drops: run inference outside it, then call `resume` with the raw string. `resume` performs the action, asks for the one repair, or finishes with the fallback sentence. `run` does both steps for you, with at most two model calls, and the counter uses it.

The `InferRequest` borrows the session's prompt buffer, so finish `complete` before the next `start` or `resume`.

## What it refuses to do

A turn gets one model call and at most one repair. There is no third attempt, no tool loop, and no chain of steps.

A `write` action runs only if the first response was already valid. If a write becomes valid only on the repair pass, the person sees the fallback sentence and `act` never runs. Reads and UI actions can still run after a repair.

The [architecture](docs/architecture.md) page follows a turn through the loop, and the [catalog reference](docs/catalog.md) lists every key.

## Install

Add `oneturn = { path = "crates/oneturn" }` to `Cargo.toml` for now, or `oneturn = "0.1"` once it is on crates.io, then `use oneturn::Session;`.

MIT OR Apache-2.0. `cargo test` runs 33 tests. Swift, Kotlin, and C bindings are not in this repository yet.
