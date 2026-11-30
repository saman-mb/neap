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

`action_key` changes the routing field in that line and in validation. `contract` replaces the generated line; an empty contract is valid when the host keeps the contract in a separate system message.

The persona is normalized to end with a newline. `persona + contract + newline` is the stable prefix. `Compiled::cache_prefix()` returns it, and its UTF-8 byte length is what the packer reports as `cache_prefix_bytes`. An empty persona and contract produce a zero-byte prefix.

## One turn

`Session::start` trims the text. Empty input ends the turn with an empty `Effect`. Otherwise it runs the `FastCheck` values in order, then `Host::try_fast`, and the first effect wins. If neither answers, it pushes the user turn onto the ring, calls `Host::context`, packs the prompt, and returns `Step::NeedModel { resume: Resume::First }`.

`Session::resume` salvages the raw string, validates the action and its fields, runs `Host::validate`, and dispatches on success. On failure it asks for the one repair. On a second failure it uses `Host::fallback` or the catalog fallback sentence.

`run` does both steps and calls `Host::complete` at most twice.

```rust
impl Host for App {
    fn complete(&mut self, req: &InferRequest) -> String { /* your model */ }
    fn context(&mut self, turn: &TurnView) -> Vec<Block> { /* live state */ }
    fn try_fast(&mut self, text: &str) -> Option<Effect> { /* no model */ }
    fn act(&mut self, call: &ActionCall) -> Effect { /* run it */ }
    fn validate(&mut self, call: &mut ActionCall) -> Result<(), String> { Ok(()) }
    fn fallback(&mut self) -> Option<Effect> { None }
}
```

For a host that owns the model call, `Session::infer_request()` exposes the packed prompt, and `Session::prompt()` returns the same buffer. `Session::seed_recent()` hydrates the ring at launch so the first post-restart prompt has history.

## The prompt

The order is fixed: stable prefix, context blocks, folded memory, recent turns, the user line, and the instruction footer. The stable prefix is the part a runtime can keep in its KV cache.

The defaults are 1400 dynamic characters, 4 recent turns, 180 characters per turn, 400 characters for the user line, 320 output tokens, and compaction after 12 excess turns into a 320-character note. The budgets are small on purpose: the app shares the device's memory with the model, so it cannot afford a long prompt or a long decode. `max_memory_chars` optionally clips a seeded memory note.

When the prompt is over budget, the packer drops memory, then the oldest recent turn, then context blocks from the end, then shortens the user text. The ring holds at most 32 turns; older user lines fold into memory.

`InferRequest.stop` is `Some("}")`, and `max_output_tokens` caps the decode. `grammar` is reserved and is always `None` in 0.1.

## Validation, repair, fallback

Salvage runs before validation. It strips a fence, slices to the outermost braces, renames the alternate action key and any declared alias to the configured key, folds the case of an action name, matches a misspelled action name to the single closest declared name, applies value maps, coerces field types, and drops unknown keys once the action is known. `salvage()` is public if you want it on its own.

Validation checks the action name, required fields, nulls, and JSON types. An integer must be whole. The action's fields become `ActionCall.args`, with the action key removed. `Host::validate` then gets a chance to normalize nested values or reject the call; an error uses the same repair path.

The repair appends one line, ending with the configured `prompt_footer`, to the same prompt and returns `Resume::Repair`. A second failed response ends with `Host::fallback` or `Compiled.fallback_text`.

A write action dispatches only when the first response validated, unless `writes_after_repair = true`. Without that opt-in, a write that becomes valid on the repair pass speaks the fallback sentence and `Host::act` is not called. Reads and UI actions may dispatch after a repair.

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
