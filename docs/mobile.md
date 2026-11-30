# Into an iOS or Android app

This page is the mobile integration pattern, validated end to end on a physical iPhone. It is use-case agnostic: the actions below are a counter's, and the domain is whatever your catalog declares. The same pattern works on both platforms, because the Rust side never changes — only who owns the model does.

neap ships the core. The bindings crate is yours: a small FFI wrapper around `Session`, generated once per platform with UniFFI. This page shows its shape, how to package it for each app store, and the two pieces that only exist on a phone — picking a model that fits the device and getting its weights onto it without lying about progress.

## What lives where

| Piece | Language | Owns |
| --- | --- | --- |
| Your UI | Swift or Kotlin | Screens, the text box, showing the reply |
| Your model runtime | Swift or Kotlin | MLX, llama.cpp, Foundation Models on iOS; LiteRT on Android |
| Weight download | Swift or Kotlin | The resumable transfer described below |
| Bindings | Generated (UniFFI) | One call boundary, no logic |
| Catalog + app logic + neap | Rust | The contract line, `context`, `try_fast`, `act` |

The split that matters: state and actions live in Rust, where neap validates them. The model stays in the app's language, because that is where the phone's inference runtimes live. Nothing crosses the boundary except the packed prompt and the raw reply.

## One turn across the boundary

`Host::complete` is a Rust trait method, so a Swift or Kotlin app cannot implement it directly. The two-phase API exists for exactly this case, and on mobile it is the only shape that works:

1. The UI receives the person's text and calls `start(text)` through the bindings.
2. Rust runs the fast checks and `try_fast`, asks `context` for live state, packs the prompt, and returns it with the budget fields — `cache_prefix_bytes`, `max_output_tokens`, `stop`. No model call has happened.
3. The app language generates with its own runtime and gets a raw string back.
4. The app calls `resume(raw)`. Rust salvages and validates the JSON against the catalog, dispatches `act`, and returns the reply and any UI hints.
5. The UI shows `reply`.

The app never holds a lock across the model call, because there is nothing to hold: the turn is two calls with the generation in between. A slow model blocks a queue, not the session.

## The bindings crate

A single small crate wraps neap for both platforms. UniFFI 0.28 generates the Swift and the Kotlin from the same Rust, so the two apps call the same surface. The whole of it, condensed:

```rust
// crates/mobile-ffi — yours, not part of neap
use std::sync::{Arc, Mutex};
use neap::{compile, ActionCall, Block, Effect, Host, InferRequest, Session, TurnView};

uniffi::setup_scaffolding!();

// The app logic implements Host in Rust. complete never runs here —
// the two-phase API keeps the model on the phone's side.
struct AppHost {
    counter: i64,
}

impl Host for AppHost {
    fn complete(&mut self, _: &InferRequest) -> String {
        unreachable!("the app language calls the model between start and resume")
    }
    fn context(&mut self, _: &TurnView) -> Vec<Block> {
        vec![Block::new(format!("Counter: {}.", self.counter))]
    }
    fn try_fast(&mut self, text: &str) -> Option<Effect> {
        match text.trim() {
            "reset" => { self.counter = 0; Some(Effect::say("Reset.")) }
            _ => None,
        }
    }
    fn act(&mut self, call: &ActionCall) -> Effect {
        // The same validated dispatch as on desktop.
        Effect::say("Done.")
    }
}

#[derive(uniffi::Record)]
pub struct TurnRequest {
    prompt: String,
    cache_prefix_bytes: u32,
    max_output_tokens: u32,
    stop: String,
}

#[derive(uniffi::Enum)]
pub enum TurnStep {
    Done { reply: String },
    NeedModel { request: TurnRequest },
}

fn to_request(req: &neap::InferRequest<'_>) -> TurnRequest {
    TurnRequest {
        prompt: req.prompt.to_string(),
        cache_prefix_bytes: req.cache_prefix_bytes as u32,
        max_output_tokens: req.max_output_tokens,
        stop: req.stop.unwrap_or("}").to_string(),
    }
}

// One opaque handle, held by the app for the conversation's life.
#[derive(uniffi::Object)]
pub struct Core {
    inner: Mutex<CoreState>,
}

struct CoreState {
    session: Session,
    host: AppHost,
}

#[uniffi::export]
impl Core {
    #[uniffi::constructor]
    pub fn new(catalog: String) -> Result<Arc<Self>, String> {
        let compiled = Arc::new(compile(&catalog).map_err(|e| e.to_string())?);
        Ok(Arc::new(Self {
            inner: Mutex::new(CoreState { session: Session::new(compiled), host: AppHost { counter: 0 } }),
        }))
    }

    pub fn start_turn(&self, text: String) -> Result<TurnStep, String> {
        let mut core = self.inner.lock().map_err(|e| e.to_string())?;
        match core.session.start(&mut core.host, &text).map_err(|e| e.to_string())? {
            neap::Step::Done(effect, _) => Ok(TurnStep::Done { reply: effect.reply }),
            neap::Step::NeedModel { .. } => {
                Ok(TurnStep::NeedModel { request: to_request(&core.session.infer_request()) })
            }
        }
    }

    // The repair pass: a second NeedModel from resume carries the repaired
    // prompt. Feed it to the model, call resume again, and the turn ends.
    pub fn resume_turn(&self, raw: String) -> Result<TurnStep, String> {
        let mut core = self.inner.lock().map_err(|e| e.to_string())?;
        match core.session.resume(&mut core.host, &raw).map_err(|e| e.to_string())? {
            neap::Step::Done(effect, _) => Ok(TurnStep::Done { reply: effect.reply }),
            neap::Step::NeedModel { .. } => {
                Ok(TurnStep::NeedModel { request: to_request(&core.session.infer_request()) })
            }
        }
    }
}
```

A second `NeedModel` from `resume` is the one repair. Feed its prompt to the model, call `resume` again, and the turn ends — with the action's reply, or the catalog's fallback sentence. There is no third call.

Also worth exporting once, while you are here: `seed_recent` to restore the last few turns from your persistence layer at launch, and `set_memory` to load the folded summary your app saved. The conversation then survives a cold start.

## iOS packaging

With `uniffi = { version = "0.28", features = ["bindgen"] }` in the crate's dependencies, the library builds with the scaffolding the bindgen needs, and the bindings generate from the built library:

```bash
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
cargo build --release --target aarch64-apple-ios
cargo build --release --target aarch64-apple-ios-sim
uniffi-bindgen swift --library target/aarch64-apple-ios/release/libmobile_ffi.a \
    --out-dir Generated/Sources/MobileFfi
xcodebuild -create-xcframework \
    -library target/aarch64-apple-ios/release/libmobile_ffi.a -headers Generated \
    -library target/aarch64-apple-ios-sim/release/libmobile_ffi.a -headers Generated \
    -output MobileFfi.xcframework
```

Drop the framework and the generated `.swift` file into the Xcode project and the calls above become plain Swift: `let core = try Core(catalog: text)`, `try core.startTurn(text:)`, `try core.resumeTurn(raw:)`. Call them from a background queue; the packing is fast, but the main thread is the UI's.

## Android packaging

```bash
cargo ndk -t arm64-v8a -t armeabi-v7a -o app/src/main/jniLibs build --release
uniffi-bindgen kotlin --library target/aarch64-linux-android/release/libmobile_ffi.so \
    --out-dir app/src/main/java/MobileFfi
```

The `.so` files land in `jniLibs`, the generated Kotlin in the package, and the calls are the same names from a coroutine on `Dispatchers.IO`.

## Picking a model that fits

One model per device, chosen once at launch from physical RAM. Two or three tiers are enough: a phone tier is a RAM bucket, and the bucket maps to one model you have actually evaluated.

Evaluate each tier's model on the real prompt your app sends — not on a friendly mirror of it — and set a floor per tier before shipping it. A tier that misses its floor ships a smaller model or no model, with the bindings untouched. The catalog's refusal list keeps a weak model safe to run; the floor keeps it useful.

Keep the bytes honest with a tiny `cargo bin` that prints the packed prompt for a fixed input. Your app-side tests assert that what the phone sends equals that output, so the two sides cannot drift apart silently.

## Getting the weights onto the phone

The model is gigabytes and the person will not keep your app open for it. The transfer has to survive the app leaving the foreground, and the progress display has to survive the app being killed.

The pattern that works, learned the hard way on a real phone:

1. **Fetch the file list once.** One request to the model hub's tree API; store the paths and sizes as a manifest next to where the files will live.
2. **Download in ranges.** Tens of megabytes per request. When a range finishes, append it to `<file>.partial` on disk before starting the next range. Promote the partial to the real filename when its size matches the manifest.
3. **Show bytes, not a feeling.** The honest percent is saved bytes plus the live task's received count, over the manifest total. Never seed the display with a placeholder percent — a resume that reads 2% while holding half the file is a bug users file.

The failure this pattern exists to prevent: a downloader that keeps the current file in a session temp file and commits only when the whole file finishes. The app suspends, the session dies, the temp file is discarded, and the person's 40% was never on disk at all. Ranges cap the loss at one range, and the system's own background transfer keeps the in-flight range going while your process is suspended.

On iOS that means one `URLSessionConfiguration.background` session. Its delegate owns the chain — append, then enqueue the next range, so the chain continues even when the system relaunches the app just for the event. Reattach at launch through `handleEventsForBackgroundURLSession`. Wrap the whole thing in a `BGContinuedProcessingTask` for the Lock Screen progress, report progress on a steady cadence or the system expires it, and know that expiration ends only the task — the URL session keeps transferring. Cancel keeps the partials; a separate remove deletes them.

On Android the same shape is WorkManager with a network constraint, or `DownloadManager` per range, plus the same partial-file rule.

## Memory rules on a phone

The OS will kill an app that oversteps, with no dialog. Three rules keep a mobile integration alive:

- Budget for the Jetsam limit, not the hardware total. The runtime's cache gets a hard cap, set once at load.
- Do not submit GPU work from the background. Metal on iOS will crash the app; warm the model only in the foreground, and re-warm on return.
- Evict on the memory warning. Free the weights, keep the session — the Rust side is small by design, and `seed_recent` restores the conversation's tail if the app is relaunched.

## Verify before shipping

- `cargo test` in the bindings crate, on the host. The turn loop, the repair path, and the fallback all run without weights.
- Per-tier eval on the real prompt, with the floor you set. A tier that misses does not ship.
- The prompt-parity bin above, run once in CI and once on device.
- On device: leave the app mid-download, kill it, come back. The percent resumes from saved bytes, and the transfer never restarted from zero.
