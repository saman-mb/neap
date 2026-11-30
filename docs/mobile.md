# Into an iOS or Android app

This page is the mobile integration pattern, validated end to end on a physical iPhone. It is use-case agnostic: the actions below are a counter's, and the domain is whatever your catalog declares. The same pattern works on both platforms, because the Rust side never changes — only who owns the model does.

neap ships the turn: the catalog contract, prompt packing, salvage, JSON validation, the repair pass, and the fallback sentence. Your app ships the effects: every hook — `context`, `try_fast`, `act` — runs as a callback into your Swift or Kotlin code, so actions write to your database, refresh your views, and speak in your app's voice.

## What lives where

| Piece | Language | Owns |
| --- | --- | --- |
| Your UI | Swift or Kotlin | Screens, the text box, showing the reply |
| Your actions | Swift or Kotlin | What each action does to your app — storage, views, haptics — through the callback interface below |
| Your model runtime | Swift or Kotlin | MLX, llama.cpp, Foundation Models on iOS; LiteRT on Android |
| Weight download | Swift or Kotlin | The resumable transfer described below |
| Bindings | Generated (UniFFI) | One call boundary, no logic |
| Catalog + turn loop | Rust | The contract line, packing, salvage, validation, repair, the fallback |

The split that matters: state and decisions live in Rust, where neap validates every action call against the catalog before your code ever sees it. The effects live in the app's language, because that is where your app's storage, views, and model runtime live. Three things cross the boundary: the packed prompt out, the raw reply in, and validated action calls out to your callbacks.

## One turn across the boundary

`Host::complete` is a Rust trait method, so a Swift or Kotlin app cannot implement it directly. The two-phase API exists for exactly this case, and on mobile it is the only shape that works:

1. The UI receives the person's text and calls `start(text)` through the bindings.
2. Rust runs the fast checks and `try_fast` (your callback, first shot at answering without the model), asks `context` (your callback) for live state, packs the prompt, and returns it with the budget fields — `cache_prefix_bytes`, `max_output_tokens`, `stop`. No model call has happened.
3. The app language generates with its own runtime and gets a raw string back.
4. The app calls `resume(raw)`. Rust salvages the JSON, validates it against the catalog, and dispatches the action — which is a call into your `act` callback. Your code performs the action and returns what to say and which UI to touch.
5. The UI shows `reply` and applies the `ui` hints your action returned.

The app never holds a lock across the model call, because there is nothing to hold: the turn is two calls with the generation in between. A slow model blocks a queue, not the session.

## The bindings crate

A single small crate wraps neap for both platforms. UniFFI 0.28 generates the Swift and the Kotlin from the same Rust, so the two apps call the same surface. The whole of it, condensed — the callback interface is the piece that hooks your actions into the agent:

```rust
// crates/mobile-ffi — yours, not part of neap
use std::sync::{Arc, Mutex};
use neap::{compile, ActionCall, Block, Effect, Host, InferRequest, Session, TurnView};

uniffi::setup_scaffolding!();

#[derive(uniffi::Record)]
pub struct EffectBridge {
    pub reply: String,
    pub ui: Vec<String>, // your strings: "refresh_counter", "haptic_success"
}

/// Every hook neap offers, as callbacks your app implements.
/// `context`, `try_fast`, `act` are the required three; `validate` and
/// `fallback` are optional — return `None` and the catalog handles it.
#[uniffi::export(callback_interface)]
pub trait AppActions: Send + Sync {
    /// Live state the prompt needs. One string per context block.
    fn context(&self, user_text: String, memory: String) -> Vec<String>;
    /// Exact-match answers that skip the model entirely.
    fn try_fast(&self, text: String) -> Option<EffectBridge>;
    /// Perform one validated action; return what to say and which UI to touch.
    fn act(&self, name: String, args_json: String) -> EffectBridge;
    /// Extra host-side checks. `Some(reason)` triggers the one repair pass.
    fn validate(&self, name: String, args_json: String) -> Option<String>;
    /// Domain fallback after two unusable replies. `None` speaks the catalog's.
    fn fallback(&self) -> Option<EffectBridge>;
}

impl From<EffectBridge> for Effect {
    fn from(e: EffectBridge) -> Self {
        Effect { reply: e.reply, ui: e.ui }
    }
}

/// The neap side of the bridge: implements Host by forwarding each hook
/// to the app's callbacks. neap has already validated the JSON against
/// the catalog by the time `act` runs — this only forwards.
struct BridgeHost {
    actions: Arc<dyn AppActions>,
}

impl Host for BridgeHost {
    fn complete(&mut self, _: &InferRequest) -> String {
        unreachable!("the app language calls the model between start and resume")
    }
    fn context(&mut self, turn: &TurnView) -> Vec<Block> {
        self.actions
            .context(turn.user_text.to_string(), turn.memory.to_string())
            .into_iter()
            .map(Block::new)
            .collect()
    }
    fn try_fast(&mut self, text: &str) -> Option<Effect> {
        self.actions.try_fast(text.to_string()).map(Into::into)
    }
    fn act(&mut self, call: &ActionCall) -> Effect {
        self.actions
            .act(call.name.clone(), call.args.to_string())
            .into()
    }
    fn validate(&mut self, call: &mut ActionCall) -> Result<(), String> {
        self.actions
            .validate(call.name.clone(), call.args.to_string())
            .map_or(Ok(()), Err)
    }
    fn fallback(&mut self) -> Option<Effect> {
        self.actions.fallback().map(Into::into)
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
    Done { reply: String, ui: Vec<String> },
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
    host: BridgeHost,
}

#[uniffi::export]
impl Core {
    // The app passes its actions in; Core holds them for its lifetime.
    #[uniffi::constructor]
    pub fn new(catalog: String, actions: Arc<dyn AppActions>) -> Result<Arc<Self>, String> {
        let compiled = Arc::new(compile(&catalog).map_err(|e| e.to_string())?);
        Ok(Arc::new(Self {
            inner: Mutex::new(CoreState {
                session: Session::new(compiled),
                host: BridgeHost { actions },
            }),
        }))
    }

    pub fn start_turn(&self, text: String) -> Result<TurnStep, String> {
        let mut core = self.inner.lock().map_err(|e| e.to_string())?;
        match core.session.start(&mut core.host, &text).map_err(|e| e.to_string())? {
            neap::Step::Done(effect, _) => Ok(TurnStep::Done { reply: effect.reply, ui: effect.ui }),
            neap::Step::NeedModel { .. } => {
                Ok(TurnStep::NeedModel { request: to_request(&core.session.infer_request()) })
            }
        }
    }

    pub fn resume_turn(&self, raw: String) -> Result<TurnStep, String> {
        let mut core = self.inner.lock().map_err(|e| e.to_string())?;
        match core.session.resume(&mut core.host, &raw).map_err(|e| e.to_string())? {
            neap::Step::Done(effect, _) => Ok(TurnStep::Done { reply: effect.reply, ui: effect.ui }),
            neap::Step::NeedModel { .. } => {
                Ok(TurnStep::NeedModel { request: to_request(&core.session.infer_request()) })
            }
        }
    }
}
```

Timing, so no one is surprised: your callbacks run synchronously, inside `start_turn` or `resume_turn`, on whatever thread made that call — so they run wherever the app called `Core` from, which should be a background queue. Two rules follow. Keep each hook fast; it is inside the turn. And never call back into `Core` from inside a callback — the turn holds the session's lock, and a nested call waits on it forever.

Also worth exporting once, while you are here: `seed_recent` to restore the last few turns from your persistence layer at launch, and `set_memory` to load the folded summary your app saved. The conversation then survives a cold start.

## Swift: the app side of the hooks

UniFFI turns `AppActions` into a Swift protocol. Implement it once; everything the agent does to your app happens here.

```swift
// CounterActions.swift — your app's half of the agent
final class CounterActions: AppActions {
    private let store: CountStore   // your persistence: SwiftData, SQLite, a file

    init(store: CountStore) { self.store = store }

    // neap calls this every model turn to pack live state into the prompt.
    func context(userText: String, memory: String) -> [String] {
        ["Counter: \(store.current)."]
    }

    // Runs before the model. Return non-nil to answer without generating.
    func tryFast(text: String) -> EffectBridge? {
        guard text.trimmingCharacters(in: .whitespaces).lowercased() == "reset" else { return nil }
        store.set(0)
        return EffectBridge(reply: "Reset.", ui: ["refresh_counter"])
    }

    // The model's JSON is already validated against the catalog here:
    // `name` is a known action and `argsJson` parses. Just do the work.
    func act(name: String, argsJson: String) -> EffectBridge {
        let args = (try? JSONDecoder().decode([String: Int].self, from: Data(argsJson.utf8))) ?? [:]
        switch name {
        case "increment":
            let next = store.add(args["step"] ?? 1)
            return EffectBridge(reply: "Counter at \(next).", ui: ["refresh_counter", "haptic_success"])
        case "decrement":
            let next = store.add(-(args["step"] ?? 1))
            return EffectBridge(reply: "Counter at \(next).", ui: ["refresh_counter"])
        default:
            return EffectBridge(reply: "I can't do that.", ui: [])
        }
    }

    // Optional: reject nonsense the catalog's flat checks can't see.
    // Returning a string makes neap run its one repair pass, not the action.
    func validate(name: String, argsJson: String) -> String? {
        let args = (try? JSONDecoder().decode([String: Int].self, from: Data(argsJson.utf8))) ?? [:]
        if name == "increment", let step = args["step"], step > 100 {
            return "step must be at most 100"
        }
        return nil
    }

    // Optional: return nil to speak the catalog's fallback sentence.
    func fallback() -> EffectBridge? { nil }
}
```

The turn loop. `startTurn` returns `Done` when a fast path answered; otherwise generate, `resumeTurn`, and at most one more generation for the repair pass.

```swift
// ChatEngine.swift — one background thread, one turn at a time
@MainActor
final class ChatEngine: ObservableObject {
    private let core: Core
    private let model: MLXInferenceRuntime   // your runtime: MLX, llama.cpp, ...
    private let queue = DispatchQueue(label: "agent.core")  // serial: one turn at a time

    @Published var reply: String = ""
    @Published var partial: String = ""     // streaming display

    init(catalog: String, store: CountStore) throws {
        core = try Core(catalog: catalog, actions: CounterActions(store: store))
        model = try MLXInferenceRuntime()
    }

    func send(_ text: String) {
        reply = ""
        queue.async {
            do {
                let (reply, ui) = try self.turn(text)
                DispatchQueue.main.async {
                    self.reply = reply
                    self.partial = ""
                    self.apply(ui)
                }
            } catch {
                DispatchQueue.main.async { self.reply = "Something went wrong." }
            }
        }
    }

    // The whole turn, on the serial queue. Every hook above runs here too.
    private func turn(_ text: String) throws -> (reply: String, ui: [String]) {
        var step = try core.startTurn(text: text)
        while case let .needModel(request) = step {
            let raw = try model.generate(
                prompt: request.prompt,
                maxTokens: Int(request.maxOutputTokens),
                stop: request.stop
            )
            // resumeTurn is Done, or NeedModel once more for the repair pass —
            // which loops back through generate. It never returns a third time.
            step = try core.resumeTurn(raw: raw)
        }
        guard case let .done(reply, ui) = step else { throw CoreError.badState }
        return (reply, ui)
    }

    // Your action returned these names; apply them to your views.
    private func apply(_ ui: [String]) {
        for name in ui {
            switch name {
            case "refresh_counter": NotificationCenter.default.post(name: .countChanged)
            case "haptic_success": UINotificationFeedbackGenerator().notificationOccurred(.success)
            default: break
            }
        }
    }
}
```

The flow when someone types "add five": `send` hops to the serial queue → `startTurn` calls your `context` and packs the prompt → MLX generates the JSON `{"action":"increment","step":5}` → `resumeTurn` validates it against the catalog and calls your `act("increment", …)` → your store is updated and "Counter at 5." plus `["refresh_counter", "haptic_success"]` come back → the main thread shows the reply and fires the refresh.

## Kotlin: the app side of the hooks

Same shape on Android. UniFFI generates an `AppActions` interface; implement it, pass it to `Core`, and drive the loop from a coroutine. The model call is whatever runtime you use — MediaPipe's LLM Inference API, llama.cpp through JNI, LiteRT.

```kotlin
// CounterActions.kt — your app's half of the agent
class CounterActions(private val store: CountStore) : AppActions {
    override fun context(userText: String, memory: String): List<String> =
        listOf("Counter: ${store.current}.")

    override fun tryFast(text: String): EffectBridge? =
        if (text.trim().equals("reset", ignoreCase = true)) {
            store.set(0)
            EffectBridge(reply = "Reset.", ui = listOf("refresh_counter"))
        } else null

    override fun act(name: String, argsJson: String): EffectBridge {
        val args = runCatching { JSONObject(argsJson) }.getOrDefault(JSONObject())
        return when (name) {
            "increment" -> {
                val next = store.add(args.optInt("step", 1))
                EffectBridge("Counter at $next.", listOf("refresh_counter", "haptic_success"))
            }
            "decrement" -> {
                val next = store.add(-args.optInt("step", 1))
                EffectBridge("Counter at $next.", listOf("refresh_counter"))
            }
            else -> EffectBridge("I can't do that.", emptyList())
        }
    }

    override fun validate(name: String, argsJson: String): String? {
        if (name == "increment") {
            val step = runCatching { JSONObject(argsJson).optInt("step", 1) }.getOrDefault(1)
            if (step > 100) return "step must be at most 100"
        }
        return null
    }

    override fun fallback(): EffectBridge? = null
}
```

```kotlin
// ChatEngine.kt — one worker, one turn at a time
class ChatEngine(catalog: String, store: CountStore, private val model: LlamaRuntime) {
    private val core = Core(catalog, CounterActions(store))
    private val engine = Dispatchers.IO.limitedParallelism(1)  // serial: one turn at a time

    var onReply: (String) -> Unit = {}
    var onEvent: (String) -> Unit = {}

    fun send(text: String) {
        CoroutineScope(engine).launch {
            try {
                val (reply, ui) = turn(text)
                withContext(Dispatchers.Main) { onReply(reply); ui.forEach(onEvent) }
            } catch (e: Exception) {
                withContext(Dispatchers.Main) { onReply("Something went wrong.") }
            }
        }
    }

    // The whole turn, on the single worker. Every hook above runs here too.
    private fun turn(text: String): Pair<String, List<String>> {
        var step = core.startTurn(text)
        while (step is TurnStep.NeedModel) {
            val r = step.request
            val raw = model.generate(r.prompt, r.maxOutputTokens.toInt(), r.stop)
            // resumeTurn is Done, or NeedModel once more for the repair pass —
            // which loops back through generate. It never returns a third time.
            step = core.resumeTurn(raw)
        }
        return when (val done = step) {
            is TurnStep.Done -> done.reply to done.ui
            else -> "" to emptyList()
        }
    }
}
```

One rule from the callback timing carries over: the hooks run on the same single worker that drives the turn, so they can touch Room or SQLite synchronously, and anything that updates the UI hops to the main dispatcher as shown.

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

Drop the framework and the generated `.swift` file into the Xcode project and the calls above become plain Swift: `let core = try Core(catalog: text, actions: CounterActions(store))`, `try core.startTurn(text:)`, `try core.resumeTurn(raw:)`. Call them from a background queue; the packing is fast, but the main thread is the UI's.

## Android packaging

```bash
cargo ndk -t arm64-v8a -t armeabi-v7a -o app/src/main/jniLibs build --release
uniffi-bindgen kotlin --library target/aarch64-linux-android/release/libmobile_ffi.so \
    --out-dir app/src/main/java/MobileFfi
```

The `.so` files land in `jniLibs`, the generated Kotlin in the package, and the calls are the same names from a coroutine on the single worker above.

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
