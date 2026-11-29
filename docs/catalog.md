# Writing a catalog

A catalog is TOML or JSON. `compile` treats input that starts with `{` as JSON. This page lists every key. The counter's own catalog, `catalogs/counter.toml`, is the complete example.

## Skeleton

```toml
[persona]
text = "Reply with one JSON object."

[pipeline]
preset = "mobile"
action_key = "action"
prompt_footer = "Return ONLY valid JSON."
repair_footer = "Return ONLY valid JSON."
guard = false
writes_after_repair = false

[fallback]
text = "I didn't catch that."

[salvage.aliases]
response = "reply"

[[salvage.map]]
field = "step"
from = ["one", "a"]
to = "1"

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

## Actions

Each action needs a `name`, a `description`, and any `fields`. The name is a lowercase identifier: letters, digits, and underscores, starting with a letter, at most 32 characters. The description is required and capped at 80 characters.

`risk` is `read`, `write`, or `ui`, and defaults to `read`. A write is a change to app state. A read is safe to repeat. `ui` is a navigation or presentation change.

`reply` is `handler` or `model`, and defaults to `handler`. A handler action speaks the sentence its `act` returns. A model action lets the JSON carry a `reply` field, which `act` can still override.

A write action cannot use `reply = "model"`. `compile` rejects it.

Names are matched with case folded. A typo within one edit of a short name, or two edits of a longer one, is recovered during salvage when exactly one action is closest. If two actions are equally close, the guess is skipped and the turn takes the normal repair path.

Mark exactly one action `fallback = true`. It is the action the model should choose when nothing else fits. Failed parsing shows `[fallback].text` to the person; the fallback action is not run automatically.

A catalog needs at least one action. More than 12 produces a warning. More than 24 is an error.

## Fields

A field has a `name`, a `type`, and an optional `required` flag. Field names follow the same rules as action names.

| Type | JSON it accepts |
| --- | --- |
| `string` | A string |
| `number` | Any JSON number |
| `integer` | A whole number, including `2.0` |
| `bool` | `true` or `false` |
| `array` | A JSON array |
| `object` | A JSON object |

`required` defaults to `false`. In the contract line, a required field gets `*` and an optional field gets `?`.

Validation rejects a missing required field, a `null`, and a value of the wrong type. Unknown keys in the JSON are dropped once the action is known, and the action key itself is removed from `ActionCall.args`. The host can add nested or domain validation in `Host::validate`; a failure uses the same one-shot repair as a malformed response.

## Budget

All limits live under `[budget]` and every key is optional.

| Key | Default | Meaning |
| --- | --- | --- |
| `max_dynamic_chars` | 1400 | Cap on the prompt after the stable prefix |
| `max_recent_turns` | 4 | Turns carried verbatim |
| `max_turn_chars` | 180 | Clip per turn |
| `max_user_chars` | 400 | Clip on the user line |
| `max_memory_chars` | no limit | Clip on the folded memory note |
| `max_output_tokens` | 320 | Decode cap passed to the host |
| `compaction_chars` | 320 | Size of the folded memory note |
| `compaction_after_turns` | 12 | Excess turns before folding |

## Salvage

Salvage repairs a near-miss before the one repair call. When the configured action key is absent, the built-in pass also accepts the other conventional key (`intent` for `action`, and `action` for `intent`) if its value names a real action. That keeps an inner field named `action` intact.

`[salvage.aliases]` maps another JSON key to a real field. The example turns `"response"` into `"reply"`. An alias applies only when the target key is absent.

`[[salvage.map]]` maps a field's values. `from` is a list matched case-insensitively, and `to` is the replacement string. The example turns `"one"` and `"a"` into `"1"` before integer coercion.

## Pipeline

`preset` is `mobile`, the only accepted value. It records the intended budget profile.

`action_key` defaults to `action` and names the top-level routing field. A host whose model contract already uses another key, such as `intent`, can set it without changing the JSON shapes.

`contract` replaces the generated contract line. An empty string is valid: the prompt then starts with the host's context blocks, which lets an app keep its contract in a separate system message.

`prompt_footer` defaults to `Return ONLY valid JSON.` and is the last line of every packed prompt.

`repair_footer` defaults to `Return ONLY valid JSON.` and is the last line of the one repair prompt. It exists separately so a host can keep a domain-specific normal footer while preserving an older repair instruction.

`guard` defaults to `false`. When true, a model-authored sentence is passed to `Host::guard`, and a rejection uses `Host::fallback` or `[fallback].text`.

`writes_after_repair` defaults to `false`. When true, a write action may dispatch after the one repair call instead of speaking the fallback.

`repeat_user_in_recent` defaults to `false`. When true, the current user line appears both in `Recent:` and in the `User:` footer, matching routers whose small models anchor on the repeated turn. It still counts inside `max_recent_turns`.

## The contract line

`compile` renders the actions into one line and keeps it in `Compiled::contract_line()`:

```text
Actions: increment{step?} | answer{reply*}. Return ONLY {"action":"<name>", ...}.
```

That line is part of the stable prefix, so its bytes stay the same for the life of the process. With `action_key = "intent"`, the generated line names `"intent"` instead. With `contract = ""`, the prefix is zero bytes.

`Host::validate` runs after catalog validation and before dispatch. It may normalize `ActionCall.args` in place; an error triggers the one repair. `Host::fallback` runs when both model responses are unusable and when a guarded sentence is rejected; return `None` to speak the catalog fallback.

## Lints

Errors stop compilation and come back as one joined message on `Error::Catalog`. Warnings come back on `Compiled::warnings` and do not stop anything.

Errors:

- an empty catalog, or a missing or duplicate fallback;
- a duplicate action name, or a name that is not a lowercase identifier;
- an empty description, or one longer than 80 characters;
- a duplicate field, an invalid field name, or an unknown field type;
- an unknown `risk` or `reply`;
- a write action with `reply = "model"`;
- an alias or value-map target that is not a known field;
- a preset other than `mobile`;
- an invalid `action_key`, or an empty `prompt_footer`;
- missing or empty fallback text;
- more than 24 actions.

Warnings:

- more than 12 actions;
- two action names close enough that a typo could reach either.
