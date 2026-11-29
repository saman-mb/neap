# Oneturn

Oneturn turns one packed prompt into one JSON action. If that output fails validation, there is one repair call. The app then handles the action. A 1.5B–4B on-device model is the target.

## What it is not

- No tool-call loop, no tool-result message fed back into the model, no planner/executor split, no MCP, no vector store, and no chat-message array beside the prompt.
- No tokio, async-trait, tracing, reqwest, rusqlite, chrono, or model runtime.
- No plugin `.so` loader.
- No proc-macro that generates a per-app staticlib.
- No stage graph, jump table, or scripting language. There is no `Stage` trait.
- No GBNF or JSON-schema generator. `InferRequest.grammar` is always `None`.

## Rust quick start

```bash
cargo run -p counter -- "add 2"
cargo run -p counter -- reset
```

`add 2` prints `Counter is 2.` `reset` prints `Reset.` The example loads `catalogs/counter.toml`, keeps an `i64` in the host, and uses a scripted model. It does not use the network.

## Catalog

Write the catalog in TOML or JSON. `compile` accepts both. JSON uses the same field names as TOML. The compiler renders one contract line and returns warnings on `Compiled`. An error lint fails compilation.

`catalogs/counter.toml` is the fixture the tests and the example load.

## Host

Implement `Host`:

- `complete` runs the model on an `InferRequest` and returns the raw string.
- `context` returns live app state as `Block`s for this turn.
- `try_fast` handles a turn with no model call.
- `act` performs one parsed action and returns an `Effect`.
- `guard` reviews a model-written sentence. The default accepts it. The catalog turns the check on.

`FastCheck` values pushed onto the session run before `try_fast`.

## start, resume, and run

`start` packs the prompt and returns `Step::NeedModel` without calling `complete`. `resume` takes the model string and either dispatches, asks for the one repair call, or finishes. Callers that share a lock use this pair so the lock is not held across inference.

`run` is the convenience path for tests and the example. It calls `start`, `complete`, and `resume`, and it does that at most twice.

`InferRequest` borrows the session buffer. Finish `complete` before the next `start` or `resume`.

## Bindings

Swift, Kotlin, and C bindings are Unit C and are not in this tree yet.
