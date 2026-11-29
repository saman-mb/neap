# Architecture

neap is built for apps that are short on memory, battery, or budget but still want a small local model to do useful work. Everything in the design follows from that: one call, one repair, fixed budgets, no async runtime, no model runtime. This page follows one turn through the loop.

neap is two long-lived objects and one trait. `Compiled` is a catalog checked once. `Session` holds one turn at a time. `Host` is your app: it owns the model and performs the action.

![A catalog compiles once. A turn starts, can answer from a fast check, or packs a prompt and waits for the host's model call. Resume salvages and validates the answer, then dispatches the action to the host. Invalid answers get one repair, then the fallback text.](../assets/architecture.svg)

## The catalog compiles once

`compile` accepts TOML or JSON. It returns `Compiled`, which holds the contract line, the persona, the budget, the fallback text, and the salvage rules. Errors stop compilation. Warnings come back in `Compiled::warnings`.

The contract line is rendered once, from the actions:

```text
Actions: increment{step?} | answer{reply*}. Return ONLY {"action":"<name>", ...}.
```

The persona is normalized to end with a newline. `persona + contract + newline` is the stable prefix. `Compiled::cache_prefix()` returns it, and its UTF-8 byte length is what the packer reports as `cache_prefix_bytes`.

## One turn

`Session::start` trims the text. Empty input ends the turn with an empty `Effect`. Otherwise it runs the `FastCheck` values in order, then `Host::try_fast`, and the first effect wins. If neither answers, it pushes the user turn onto the ring, calls `Host::context`, packs the prompt, and returns `Step::NeedModel { resume: Resume::First }`.

`Session::resume` salvages the raw string, validates the action and its fields, and dispatches on success. On failure it asks for the one repair. On a second failure it returns the fallback sentence.

`run` does both steps and calls `Host::complete` at most twice.

```rust
impl Host for App {
    fn complete(&mut self, req: &InferRequest) -> String { /* your model */ }
    fn context(&mut self, turn: &TurnView) -> Vec<Block> { /* live state */ }
    fn try_fast(&mut self, text: &str) -> Option<Effect> { /* no model */ }
    fn act(&mut self, call: &ActionCall) -> Effect { /* run it */ }
}
```

## The prompt

The order is fixed: stable prefix, folded memory, context blocks, recent turns, the user line, and the instruction footer. The stable prefix is the part a runtime can keep in its KV cache.

The defaults are 1400 dynamic characters, 4 recent turns, 180 characters per turn, 400 characters for the user line, 320 output tokens, and compaction after 12 excess turns into a 320-character note. The budgets are small on purpose: the app shares the device's memory with the model, so it cannot afford a long prompt or a long decode.

When the prompt is over budget, the packer drops memory, then the oldest recent turn, then context blocks from the end, then shortens the user text. The ring holds at most 32 turns; older user lines fold into memory.

`InferRequest.stop` is `Some("}")`, and `max_output_tokens` caps the decode. `grammar` is reserved and is always `None` in 0.1.

## Validation, repair, fallback

Salvage runs before validation. It strips a fence, slices to the outermost braces, renames `intent` and any declared alias to `action`, folds the case of an action name, matches a misspelled action name to the single closest declared name, applies value maps, coerces field types, and drops unknown keys once the action is known. `salvage()` is public if you want it on its own.

Validation checks the action name, required fields, nulls, and JSON types. An integer must be whole. The action's fields become `ActionCall.args`, with `action` removed.

The repair appends one line to the same prompt and returns `Resume::Repair`. A second failed response ends with `Compiled.fallback_text`.

A write action dispatches only when the first response validated. If a write becomes valid on the repair pass, the fallback sentence is spoken and `Host::act` is not called. Reads and UI actions may dispatch after a repair.

## Replies and guard

With `reply = "handler"`, the action's `Effect.reply` is spoken. With `reply = "model"`, the JSON `reply` string is spoken unless `Host::act` returns a non-empty reply, which wins.

With `guard = true`, a model sentence goes to `Host::guard`, and `false` replaces it with the fallback text. Handler sentences skip the guard.

## Threading

`start` returns `NeedModel` before any model work. Drop your lock, call `Host::complete`, then call `resume`. The request borrows the session's prompt buffer, so `complete` has to finish before the next call.

`Host` is borrowed for the call, so it does not need to be `Send`. `FastCheck` is stored in the session and does need `Send`.

## The crate

| File | Holds |
| --- | --- |
| `catalog.rs` | Parsing, lints, the contract line, and the compiled limits |
| `pack.rs` | Prompt assembly, the stable prefix, and trimming |
| `salvage.rs` | JSON repair and salvage notes |
| `session.rs` | The turn, the ring, memory, and dispatch |
| `memory.rs` | The deterministic fold from dropped turns |
| `host.rs` | `Host`, `FastCheck`, the request and effect types |
| `error.rs` | Session errors, such as resuming when idle |
