# Using neap on each platform

neap is pure Rust with no runtime baggage, so the one core compiles to native code for practically any target a low-resource app runs on: a phone, a laptop on battery, a desktop. The session and host code is the same everywhere. What changes is who owns the model and how the Rust core is packaged for the app.

| App | Status |
| --- | --- |
| A Rust binary on macOS, Windows, or Linux | Works today |
| A Swift app on iOS | Rust core builds; the Swift bindings are the next piece |
| A Kotlin app on Android | Rust core builds; the Kotlin bindings are the next piece |

The bindings mean a small FFI crate that exports `compile`, `Session::run`, `Session::start`, and `Session::resume`, plus callback hooks for the five `Host` methods. That crate is not in this repository yet. The Rust it wraps is unchanged. The [mobile integration guide](mobile.md) shows that crate's shape, the packaging commands for both stores, and the on-device pieces — model selection and resumable weight downloads — that the production iPhone integration validated.

The shape is the same everywhere, so one diagram covers all three apps. Only the middle box changes per platform:

![The user's text reaches the app's own code — Swift, Kotlin, or Rust — which calls run through the bindings on mobile, or directly on desktop. On the Rust side, neap packs the prompt and calls Host::complete back, which drives the model runtime the app already uses. The raw string returns through resume, is validated with one repair allowed, and dispatch hands the action to Host::act, which changes app state and returns the reply. The app owns the model; neap never sees the runtime.](../assets/integration.svg)

<details>
<summary>Mermaid source</summary>

```mermaid
flowchart LR
  subgraph yours["the app, in your language"]
    app["app code: state + UI"]
    model["the model: llama.cpp, MLX, Foundation Models, or LiteRT"]
  end
  person(("the person"))
  person -- "text" --> app
  app -- "run(text)" --> ffi["bindings: only on iOS and Android"]
  ffi -- "FFI call" --> neap["neap: Compiled + Session + Host callbacks"]
  neap -- "complete: the packed prompt" --> model
  model -- "raw string" --> neap
  neap -- "act: ActionCall" --> app
  app -- "Effect: reply" --> person
```

</details>

## The catalog

The catalog is a short TOML or JSON file where your app declares what the person can ask it to do. It is the only contract between you and the model: the model never sees your code, your types, or your state. It sees the actions you declared, rendered into one contract line at the top of the prompt, and it answers with one JSON object naming an action.

You use it to list the things your app already knows how to do, each with the fields your code needs when it runs. `catalogs/counter.toml` is a complete one, and the code below wires it up on every platform:

```toml
[persona]
text = "Reply with one JSON object."

[pipeline]
preset = "mobile"
guard = false

[fallback]
text = "I didn't catch that."

[salvage.aliases]
response = "reply"

[[salvage.map]]
field = "step"
from = ["one", "a"]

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

`compile` renders the actions into one line the model must answer:

```text
Actions: increment{step?} | answer{reply*}. Return ONLY {"action":"<name>", ...}.
```

When the person types "add one", the model answers `{"action":"increment","step":"one"}` or `{"action":"increment","step":1}` — the salvage keys quietly repair the small mistakes, renaming `response` to `reply` and mapping the word "one" to `1`. neap validates the answer against the catalog and hands `act` the typed fields. Anything the catalog does not declare is rejected, so the model cannot invent a capability your app never wrote. `risk = "write"` marks the unsafe-to-guess kind: a write runs only when the model's first reply was valid. Exactly one action carries `fallback = true`; its sentence is what the person hears after two bad replies.

The [catalog reference](catalog.md) lists every key, the lints, and every salvage rule.

## macOS, Windows, and Linux

Add the crate to the app's `Cargo.toml` and call `Session::run` from the code that handles a user message.

```toml
[dependencies]
neap = { path = "../neap/crates/neap" }
```

```bash
cargo build --release
```

The counter is a complete example on all three:

```bash
cargo run -p counter -- "add 2"
cargo run -p counter -- reset
```

If your UI owns the main thread, run the turn off it. `run` calls `complete` synchronously, so a slow model would block the UI. Use `start` and `resume` if you also need to drop a lock around the model call:

1. `start` packs the prompt and returns `Step::NeedModel`.
2. Drop the lock, call `complete`, then `resume` with the string.
3. `resume` performs the action, asks for the one repair, or returns the fallback.

The whole integration in Rust, against the catalog above:

```rust
use std::sync::Arc;
use neap::{compile, ActionCall, Block, Effect, Host, InferRequest, Session, TurnView};

struct Counter {
    value: i64,
}

impl Host for Counter {
    fn complete(&mut self, req: &InferRequest) -> String {
        // Your runtime, linked straight into this binary: send the
        // packed prompt, return the raw reply.
        llama.generate(&req.prompt)
    }

    fn context(&mut self, _: &TurnView) -> Vec<Block> {
        vec![Block::new(format!("counter: {}", self.value))]
    }

    fn try_fast(&mut self, text: &str) -> Option<Effect> {
        if text.trim().eq_ignore_ascii_case("reset") {
            self.value = 0;
            return Some(Effect::say("Reset."));
        }
        None
    }

    fn act(&mut self, call: &ActionCall) -> Effect {
        match call.name.as_str() {
            "increment" => {
                let step = call.args.get("step").and_then(|v| v.as_i64()).unwrap_or(1);
                self.value += step;
                Effect::say(format!("Counter at {}.", self.value))
            }
            _ => Effect::say("Done."),
        }
    }
}

fn main() -> Result<(), neap::Error> {
    let compiled = Arc::new(compile(include_str!("counter.toml"))?);
    let mut session = Session::new(compiled);
    let mut counter = Counter { value: 0 };

    // Wherever your app receives a message from the person.
    let (effect, _) = session.run(&mut counter, "add one")?;
    println!("{}", effect.reply);
    Ok(())
}
```

The full version, with argument handling and the model's reply scripted so it runs without weights, is `examples/counter/src/main.rs`. The catalog declares the actions; `act` is the only place they run. Nothing the person types reaches your app except through a declared, validated action.

The model runtime is yours. On macOS, MLX is available through its Swift package, so a SwiftUI app can use `neap` through the iOS path instead. In a Rust binary, llama.cpp and other C or Rust runtimes link normally.

## iOS

The crate compiles for the iOS targets today:

```bash
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
cargo build -p neap --release --target aarch64-apple-ios
```

That builds the Rust library, not yet a static library that Xcode can link. The missing piece is a `staticlib` wrapper with an FFI surface, or a UniFFI crate, plus the generated Swift bindings. The [mobile integration guide](mobile.md) covers both, end to end.

Once that wrapper exists, the integration is:

1. Build the static library for the device and the simulator.
2. Combine them into an XCFramework, or link the device library directly.
3. Add the XCFramework to the Xcode target.
4. In Swift, implement the five host callbacks. `complete` calls MLX or Foundation Models, and `act` changes app state.
5. Call the session from a background queue and return the `Effect` to the main queue.

Swift owns the model because MLX and Foundation Models are Swift frameworks. neap never sees the runtime.

The Swift side of the same catalog. The bindings are the next piece; the names below are the surface they will expose, and the Rust underneath them is unchanged:

```swift
let compiled = try Neap.compile(catalogToml)   // counter.toml from the app bundle
let session = NeapSession(compiled)

struct CounterHost: NeapHost {
    var app: AppState

    // Runs on your background queue.
    func complete(_ req: InferRequest) -> String {
        // MLX or Foundation Models: send the packed prompt, return raw text.
        mlx.generate(prompt: req.prompt)
    }

    func context(_ turn: TurnView) -> [Block] {
        [Block(text: "counter: \(app.counter)")]
    }

    func tryFast(_ text: String) -> Effect? { nil }

    func act(_ call: ActionCall) -> Effect {
        switch call.name {
        case "increment":
            let step = call.args["step"] as? Int ?? 1
            app.counter += step
            return Effect.say("Counter at \(app.counter).")
        default:
            return Effect.say("Done.")
        }
    }
}

// When the person sends a message:
let effect = try session.run(CounterHost(app: app), "add one")
DispatchQueue.main.async { model.reply = effect.reply }
```

Same catalog, same contract line, same validation. Only the language of `complete` and `act` changed.

## Android

The crate compiles for the Android targets today:

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo build -p neap --release --target aarch64-linux-android
```

That builds the Rust library. To put it in an APK, the missing piece is a `cdylib` wrapper with JNI exports, or a UniFFI crate, plus the generated Kotlin bindings.

Once that wrapper exists, the integration is:

1. Install `cargo-ndk`.
2. Build the library for the ABIs you ship.
3. Copy the `.so` files into `app/src/main/jniLibs`.
4. In Kotlin, implement the host callbacks. `complete` calls LiteRT, and `act` changes app state.
5. Call the session from a background dispatcher and return the `Effect` to the main dispatcher.

The Kotlin side of the same catalog, through JNI or UniFFI:

```kotlin
val compiled = Neap.compile(catalogToml)   // counter.toml from the assets
val session = NeapSession(compiled)

class CounterHost(private val app: AppState) : NeapHost {
    override fun complete(req: InferRequest): String =
        liteRt.generate(req.prompt)          // LiteRT, on a worker thread

    override fun context(turn: TurnView): List<Block> =
        listOf(Block("counter: ${app.counter}"))

    override fun tryFast(text: String): Effect? = null

    override fun act(call: ActionCall): Effect = when (call.name) {
        "increment" -> {
            val step = (call.args["step"] as? Double)?.toInt() ?: 1
            app.counter += step
            Effect.say("Counter at ${app.counter}.")
        }
        else -> Effect.say("Done.")
    }
}

// When the person sends a message:
scope.launch {
    val effect = session.run(CounterHost(app), "add one")
    withContext(Dispatchers.Main) { viewState.reply = effect.reply }
}
```

## Sharing the boundary

The host boundary is strings. The prompt goes in as UTF-8, the model's raw output comes back as UTF-8, and the effect comes back as a sentence plus a list of UI hint strings. Keep JSON and text in UTF-8 across every language boundary.

A turn is synchronous. The library never spawns a thread, never awaits a future, and never calls the model on its own. That keeps the boundary simple on iOS and Android, where the model runtime lives on the platform side.

## What the crate does not do

It does not run the model, choose a quantization, own a tokenizer, draw UI, or keep a database. Those stay in the app.
