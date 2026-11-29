# neap

![A low wave under a quarter moon. The tide barely rises.](docs/neap.svg)

> a tide of minimum range occurring at the first and the third quarters of the moon.
>
> Merriam-Webster, [*neap tide*](https://www.merriam-webster.com/dictionary/neap%20tide). Pronounced neep.

neap lets a small model choose one action from a list your app already wrote. It packs a short prompt, reads one JSON object, and hands that action to your code. If the JSON is not valid, the model gets one repair, and then it stops.

You bring the model runtime. neap is built for a 1.5B to 4B model on a phone.

## Try the counter

The counter is a small app in this repo. It has two actions, `increment` and `answer`, and it keeps one number.

```bash
cargo run -p counter -- "add 2"
cargo run -p counter -- reset
```

`add 2` prints `Counter is 2.` `reset` prints `Reset.` The counter answers `reset` itself, before any model call. The example scripts the model's reply, so it needs no network and no weights.

## Write down the actions

A catalog is a TOML or JSON file. `compile` accepts either. This is the counter's catalog, with the salvage table left out:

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

Give every action a short name, a description of 80 characters or fewer, and the fields it may carry. `compile` keeps one contract line from that list. For the counter it is:

```text
Actions: increment{step?} | answer{reply*}. Return ONLY {"action":"<name>", ...}.
```

A question mark means the field is optional. A star means the model has to include it.

`risk = "write"` is a change to app state. `reply = "handler"` means your code chooses the sentence. `reply = "model"` means the JSON may include the sentence, and your own reply replaces it when you return one.

Mark one action `fallback = true`. That is the action the model should pick when nothing else fits. If parsing still fails, the person sees the text in `[fallback]`. neap leaves that action for the model to choose. It does not run the action on its own.

Warnings come back with the catalog. Any error stops compilation. The full counter catalog, including the salvage table, is `catalogs/counter.toml`.

## Connect your app

Implement `Host`.

- `complete` sends the packed prompt to your model and returns the raw string.
- `context` adds this turn's live state as `Block`s. A block is a piece of text. When the prompt is over budget, memory goes first, then the oldest history, then blocks from the end.
- `try_fast` handles a turn you can answer without the model. In the counter, `reset` works this way.
- `act` performs the one action. It returns an `Effect`: the sentence to show, and any UI hints.
- `guard` reviews a sentence that came from the model. It accepts by default. Set `guard = true` in the catalog to turn the check on.

`FastCheck` values pushed onto the session run before `try_fast`. The first one that returns an effect wins.

## Hold a lock across inference

`start` packs the prompt and returns `Step::NeedModel`. It does not call the model. Drop your lock, run inference, then call `resume` with the string you got back. `resume` performs the action, asks for the one repair, or finishes with the fallback sentence.

`run` does that pair for you, at most twice. The counter and the tests use it.

The request borrows the session's prompt buffer. Finish `complete` before the next `start` or `resume`.

A `write` action runs only when the first answer was already valid. If a write shows up valid only on the repair pass, the person sees the fallback sentence and `act` is left uncalled. A read or a UI action can still run after a repair.

## Bindings

Swift, Kotlin, and C bindings are not in this repository yet.
