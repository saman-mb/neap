![An etched crescent moon with the word neap coming out of its hollow, above one low wave.](assets/hero.png)

[![crates.io](https://img.shields.io/crates/v/neap.svg)](https://crates.io/crates/neap)
[![docs.rs](https://docs.rs/neap/badge.svg)](https://docs.rs/neap)
[![ci](https://github.com/saman-mb/neap/actions/workflows/ci.yml/badge.svg)](https://github.com/saman-mb/neap/actions/workflows/ci.yml)
[![license](https://img.shields.io/badge/license-MIT%2FApache--2.0-blue.svg)](LICENSE-MIT)

> The moon asks once. The tide answers.

**neap** puts a small local model to work on a phone, a Raspberry Pi, or any device short on memory, battery, or budget. Frontier models try to do everything. A specialist does a few actions well — and neap holds it to that list.

Your app declares the actions it allows in a short TOML or JSON catalog. The model reads one packed prompt and returns one JSON object naming an action. neap validates that object, hands it to your code, and stops. Small models are cheap, private, and offline, but on their own they invent actions and emit broken JSON. The contract is what makes them safe to wire into a real app.

- One model call per turn, and at most one repair.
- No async runtime, no model runtime, and no network in the crate.
- Pure Rust — one core for iOS, Android, desktop, and embedded hosts.

Train the specialist on Apple Silicon with [cutter-lm](https://github.com/saman-mb/cutter-lm), then run it here under the catalog.

## Install

neap is on crates.io. Add it like any other dependency:

```toml
# Cargo.toml
[dependencies]
neap = "0.2"
```

## Use it

Integration is three pieces: a catalog file that declares what the user can ask for, a `Host` implementation that connects neap to your model and your app state, and one call to `Session::run` wherever your app receives a user message.

### 1. Declare the actions

Write a catalog next to your app's code. Each action names one thing the user can ask for, describes it for the model, and lists the fields your code receives:

```toml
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

The catalog is the only contract between you and the model. The model never sees your code, your types, or your state — it sees the actions you declared, rendered into one line at the top of the prompt:

```text
Actions: increment{step?} | answer{reply*}. Return ONLY {"action":"<name>", ...}.
```

The model chooses from these names and descriptions; your `act` code receives the validated fields. `risk = "write"` marks the unsafe-to-guess kind: a write runs only when the model's first reply was already valid. Mark exactly one action `fallback = true` — its sentence is what the person hears when parsing fails twice. The [catalog reference](docs/catalog.md) lists every key.

### 2. Implement `Host` on your app's state

`Host` is the seam between neap and everything your app already has:

```rust
use neap::{ActionCall, Block, Effect, Host, InferRequest, TurnView};

struct App {
    counter: i64,
}

impl Host for App {
    // Your model. neap hands you the packed prompt; send it to the runtime
    // you already use — llama.cpp, MLX, LiteRT, Foundation Models — and
    // return the raw reply text.
    fn complete(&mut self, request: &InferRequest) -> String {
        my_model.generate(&request.prompt)
    }

    // Live state for this turn's prompt, as plain text blocks.
    fn context(&mut self, turn: &TurnView) -> Vec<Block> {
        vec![Block::new(format!("Counter: {}.", self.counter))]
    }

    // Answer without the model when you can. Return None to use the model.
    fn try_fast(&mut self, text: &str) -> Option<Effect> {
        if text.trim() == "reset" {
            self.counter = 0;
            Some(Effect::say("Reset."))
        } else {
            None
        }
    }

    // The model's choice, validated against the catalog. `call.name` is a
    // declared action; `call.args` are the fields, already typed. Run it,
    // return the reply.
    fn act(&mut self, call: &ActionCall) -> Effect {
        match call.name.as_str() {
            "increment" => {
                let step = call.args.get("step").and_then(|v| v.as_i64()).unwrap_or(1);
                self.counter += step;
                Effect::say(format!("Counter at {}.", self.counter))
            }
            _ => Effect::say("Done."),
        }
    }
}
```

### 3. Run a turn when a message arrives

Compile the catalog once at startup and keep the session for the conversation:

```rust
use std::sync::Arc;
use neap::{compile, Session};

fn main() -> Result<(), neap::Error> {
    let compiled = Arc::new(compile(include_str!("counter.toml"))?);
    let mut session = Session::new(compiled);
    let mut app = App { counter: 0 };

    // Call this wherever your app receives a message from the person.
    let (effect, _trace) = session.run(&mut app, "add 2")?;

    println!("{}", effect.reply); // your UI shows the reply
    Ok(())
}
```

That is the whole integration. One turn: neap packs the prompt from the catalog, your context, and the recent conversation, asks the model once, validates the returned JSON against your actions, calls `act` with clean fields, and hands you the sentence on `Effect.reply`. Two bad replies end in the fallback sentence — never a hang, never a surprise write.

You can run both halves today without weights, the model's reply scripted:

```bash
cargo run -p neap --example minimal
cargo run -p counter -- "add 2"
cargo run -p counter -- reset
```

The counter is a complete working integration: it reads `catalogs/counter.toml`, keeps state across calls, and answers like the code above. Swap `my_model.generate` for your real runtime and everything else stays the same.

## Platforms

neap is pure Rust, so the same core compiles to native code wherever the app runs — a phone short on memory, a laptop short on battery. What changes per platform is only who owns the model.

| App | Where neap runs | Model runtime | Today |
| --- | --- | --- | --- |
| macOS, Windows, Linux | A Rust binary or a Rust core inside Tauri or egui | Yours, in Rust | Works |
| iOS | A Rust static library inside the Xcode project | MLX or Foundation Models, in Swift | Rust core done; bindings next |
| Android | A Rust library inside the APK | LiteRT, in Kotlin | Rust core done; bindings next |

### macOS, Windows, and Linux

Add the crate to your binary and call `Session::run` from the code that handles a user message. If your UI runs on the main thread, run the model on a worker and keep the lock out of the model call with `start` and `resume`.

The counter is a complete desktop example and runs on all three:

```bash
cargo run -p counter -- "add 2"
cargo run -p counter -- reset
```

### iOS

The Rust core is ready. A Swift app links it as a static library and calls it through an FFI surface. Swift keeps the model, so `complete` calls MLX or Foundation Models, and `act` changes the app's state.

The FFI crate and generated Swift bindings are the next piece of work and are not in this repository yet. The Rust side that they wrap is `Session`, `Compiled`, and `Host`, unchanged.

### Android

The same shape: a Rust library packaged in the APK, called from Kotlin through JNI or UniFFI. Kotlin keeps the model, so `complete` calls LiteRT. The FFI crate is not here yet.

The [platform notes](docs/platforms.md) list the target triples and the build commands for each, including the pieces still to add.

## The catalog

A catalog is TOML or JSON, kept next to your code. Every action has a `name`, a `description` of 80 characters or fewer — the words the model reads to choose — and any fields. `compile` renders the actions into the one contract line shown above and checks the whole file once at startup.

`risk` is `read`, `write`, or `ui`. `reply = "handler"` means your code chooses the sentence; `reply = "model"` lets the JSON carry one. Mark exactly one action `fallback = true`; the person sees `[fallback].text` when parsing fails twice.

A misspelled action name is matched to the closest declared name when one is clearly closest, so `incrment` still reaches `increment`. `compile` warns when two action names are close enough for that match to be ambiguous.

The [catalog reference](docs/catalog.md) shows the whole counter catalog, annotated, and lists every key, budget, salvage rule, and lint.

## The Host

Only `complete` touches your model. It gets the packed prompt and returns the raw string. The request also carries `cache_prefix_bytes`, `max_output_tokens` (320 by default), and `stop` (`}`).

`context` returns this turn's live state as `Block`s. `try_fast` can answer without inference. `act` performs the chosen action and returns an `Effect`. `guard` reviews a model sentence when the catalog sets `guard = true`.

`start` packs the prompt and returns `Step::NeedModel` before any model work, so the caller can drop a lock. `resume` takes the raw string and performs the action, asks for the one repair, or finishes with the fallback sentence. `run` does both.

## What it refuses

The refusal list is the point: it is what makes a small model safe to wire into a real app. A turn gets one model call and at most one repair. There is no third attempt, no tool loop, and no chain of steps.

A `write` action runs only when the first response was already valid. If a write becomes valid only on the repair pass, the person sees the fallback sentence and `act` is not called. Reads and UI actions can still run after a repair.

## Train the specialist

neap does not train weights. For Apple Silicon LoRA training, fuse, quantize, and eval of a tiny specialist aimed at phones and other low-memory devices, use [cutter-lm](https://github.com/saman-mb/cutter-lm). cutter-lm produces the model; neap holds it to the catalog at runtime.

## Docs and license

The [architecture](docs/architecture.md) page follows a turn through the loop. The [catalog reference](docs/catalog.md) lists every key. The [platform notes](docs/platforms.md) cover linking. The [mobile integration guide](docs/mobile.md) walks an iOS or Android app end to end: bindings, packaging, choosing a model per device, and downloading its weights without losing progress.

MIT OR Apache-2.0. `cargo test` runs the crate tests.
