![An etched crescent moon with the word neap coming out of its hollow, above one low wave.](assets/hero.png)

> The moon asks once. The tide answers.

**neap is a Rust library** for running one action from a small on-device model. Your app declares the actions it allows in a short TOML or JSON catalog. A 1.5B to 4B model reads one packed prompt and returns one JSON object naming an action. neap validates that object, hands it to your code, and stops.

- One model call per turn, and at most one repair.
- No async runtime, no model runtime, and no network in the crate.
- Runs on macOS, Windows, Linux, iOS, and Android.

## Install

neap is not on crates.io yet. Add a checkout of this repository:

```toml
# Cargo.toml
[dependencies]
neap = { path = "/path/to/neap/crates/neap" }
```

Once it is published, the same line becomes `neap = "0.1"`.

## Use it

A catalog names the actions and their fields:

```toml
[persona]
text = "Reply with one JSON object."

[fallback]
text = "I didn't catch that."

[[action]]
name = "ack"
description = "Acknowledge the message"
reply = "handler"
fallback = true
```

Implement `Host` and run one turn:

```rust
use std::sync::Arc;
use neap::{compile, ActionCall, Block, Effect, Host, InferRequest, Session, TurnView};

struct App;

impl Host for App {
    fn complete(&mut self, request: &InferRequest) -> String {
        // Send request.prompt to your runtime and return its raw text.
        r#"{"action":"ack"}"#.to_string()
    }
    fn context(&mut self, _: &TurnView) -> Vec<Block> { Vec::new() }
    fn try_fast(&mut self, _: &str) -> Option<Effect> { None }
    fn act(&mut self, _: &ActionCall) -> Effect {
        Effect::say("acknowledged")
    }
}

fn main() -> Result<(), neap::Error> {
    let compiled = Arc::new(compile(include_str!("catalog.toml"))?);
    let mut session = Session::new(compiled);
    let (effect, trace) = session.run(&mut App, "say hello")?;
    println!("{} ({})", effect.reply, trace.finished_at);
    Ok(())
}
```

The full, runnable version is `crates/neap/examples/minimal.rs`. It scripts the model's reply, so it needs no weights:

```bash
cargo run -p neap --example minimal
```

Replace the scripted string with a call to MLX, llama.cpp, LiteRT, or Foundation Models, and the rest stays the same.

## Platforms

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

A catalog is TOML or JSON. Every action has a `name`, a `description` of 80 characters or fewer, and any fields. `compile` renders the actions into one contract line and keeps it:

```text
Actions: ack. Return ONLY {"action":"<name>", ...}.
```

`risk` is `read`, `write`, or `ui`. `reply = "handler"` means your code chooses the sentence. `reply = "model"` lets the JSON carry one. Mark exactly one action `fallback = true`. The person sees `[fallback].text` when parsing fails twice.

A misspelled action name is matched to the closest declared name when one is clearly closest, so `incrment` still reaches `increment`. `compile` warns when two action names are close enough for that match to be ambiguous.

The [catalog reference](docs/catalog.md) lists every key and every lint.

## The Host

Only `complete` touches your model. It gets the packed prompt and returns the raw string. The request also carries `cache_prefix_bytes`, `max_output_tokens` (320 by default), and `stop` (`}`).

`context` returns this turn's live state as `Block`s. `try_fast` can answer without inference. `act` performs the chosen action and returns an `Effect`. `guard` reviews a model sentence when the catalog sets `guard = true`.

`start` packs the prompt and returns `Step::NeedModel` before any model work, so the caller can drop a lock. `resume` takes the raw string and performs the action, asks for the one repair, or finishes with the fallback sentence. `run` does both.

## What it refuses

A turn gets one model call and at most one repair. There is no third attempt, no tool loop, and no chain of steps.

A `write` action runs only when the first response was already valid. If a write becomes valid only on the repair pass, the person sees the fallback sentence and `act` is not called. Reads and UI actions can still run after a repair.

## Docs and license

The [architecture](docs/architecture.md) page follows a turn through the loop. The [catalog reference](docs/catalog.md) lists every key. The [platform notes](docs/platforms.md) cover linking.

MIT OR Apache-2.0. `cargo test` runs the crate tests.
