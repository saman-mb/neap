# Using neap on each platform

neap is pure Rust with no runtime baggage, so the one core compiles to native code for practically any target a low-resource app runs on: a phone, a laptop on battery, a desktop. The session and host code is the same everywhere. What changes is who owns the model and how the Rust core is packaged for the app.

| App | Status |
| --- | --- |
| A Rust binary on macOS, Windows, or Linux | Works today |
| A Swift app on iOS | Rust core builds; the Swift bindings are the next piece |
| A Kotlin app on Android | Rust core builds; the Kotlin bindings are the next piece |

The bindings mean a small FFI crate that exports `compile`, `Session::run`, `Session::start`, and `Session::resume`, plus callback hooks for the five `Host` methods. That crate is not in this repository yet. The Rust it wraps is unchanged.

## macOS, Windows, and Linux

![The user's text reaches the app's own code, which calls neap directly with run. neap packs the prompt and asks the model runtime, llama.cpp or MLX linked into the same binary, for one completion through Host::complete. The raw string comes back, resume validates it with one repair allowed, and dispatch hands the action to Host::act, which changes app state and returns the reply the person hears. Everything links into one binary; there is no FFI boundary.](../assets/integration-desktop.svg)

<details>
<summary>Mermaid source</summary>

```mermaid
flowchart LR
  app["app code: UI + state, implements Host"]
  neap["neap: Compiled + Session"]
  model["model runtime: llama.cpp or MLX, in Rust"]
  person(("the person"))
  person -- "text" --> app
  app -- "run(text)" --> neap
  neap -- "complete: the packed prompt" --> model
  model -- "raw string" --> neap
  neap -- "act: ActionCall" --> app
  app -- "Effect: reply" --> person
```

</details>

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

The model runtime is yours. On macOS, MLX is available through its Swift package, so a SwiftUI app can use `neap` through the iOS path instead. In a Rust binary, llama.cpp and other C or Rust runtimes link normally.

## iOS

![The user's text reaches the SwiftUI app, which calls run through the Swift bindings and the XCFramework. On the Rust side, neap packs the prompt and calls Host::complete back across the boundary, which drives MLX or Foundation Models in Swift. The raw string returns through resume, is validated with one repair allowed, and dispatch hands the action to Host::act in the app, which returns the reply the person hears. Swift owns the model; neap never sees the runtime.](../assets/integration-ios.svg)

<details>
<summary>Mermaid source</summary>

```mermaid
flowchart LR
  subgraph swift["Swift owns the model"]
    app["SwiftUI app: state + UI"]
    model["MLX or Foundation Models"]
  end
  person(("the person"))
  person -- "text" --> app
  app -- "run(text)" --> ffi["Swift bindings + XCFramework: the next piece"]
  ffi -- "FFI call" --> neap["neap: Compiled + Session + Host callbacks"]
  neap -- "complete: the packed prompt" --> model
  model -- "raw string" --> neap
  neap -- "act: ActionCall" --> app
  app -- "Effect: reply" --> person
```

</details>

The crate compiles for the iOS targets today:

```bash
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
cargo build -p neap --release --target aarch64-apple-ios
```

That builds the Rust library, not yet a static library that Xcode can link. The missing piece is a `staticlib` wrapper with an FFI surface, or a UniFFI crate, plus the generated Swift bindings.

Once that wrapper exists, the integration is:

1. Build the static library for the device and the simulator.
2. Combine them into an XCFramework, or link the device library directly.
3. Add the XCFramework to the Xcode target.
4. In Swift, implement the five host callbacks. `complete` calls MLX or Foundation Models, and `act` changes app state.
5. Call the session from a background queue and return the `Effect` to the main queue.

Swift owns the model because MLX and Foundation Models are Swift frameworks. neap never sees the runtime.

## Android

![The user's text reaches the Compose app, which calls run through the JNI or UniFFI bindings packed in the APK. On the Rust side, neap packs the prompt and calls Host::complete back across the boundary, which drives LiteRT in Kotlin. The raw string returns through resume, is validated with one repair allowed, and dispatch hands the action to Host::act in the app, which returns the reply the person hears. Kotlin owns the model; neap never sees the runtime.](../assets/integration-android.svg)

<details>
<summary>Mermaid source</summary>

```mermaid
flowchart LR
  subgraph kotlin["Kotlin owns the model"]
    app["Compose app: state + UI"]
    model["LiteRT, in Kotlin"]
  end
  person(("the person"))
  person -- "text" --> app
  app -- "run(text)" --> ffi["JNI or UniFFI bindings: the next piece"]
  ffi -- "FFI call" --> neap["neap: Compiled + Session + Host callbacks"]
  neap -- "complete: the packed prompt" --> model
  model -- "raw string" --> neap
  neap -- "act: ActionCall" --> app
  app -- "Effect: reply" --> person
```

</details>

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

## Sharing the boundary

The host boundary is strings. The prompt goes in as UTF-8, the model's raw output comes back as UTF-8, and the effect comes back as a sentence plus a list of UI hint strings. Keep JSON and text in UTF-8 across every language boundary.

A turn is synchronous. The library never spawns a thread, never awaits a future, and never calls the model on its own. That keeps the boundary simple on iOS and Android, where the model runtime lives on the platform side.

## What the crate does not do

It does not run the model, choose a quantization, own a tokenizer, draw UI, or keep a database. Those stay in the app.
