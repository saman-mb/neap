use std::sync::Arc;

use neap::{compile, ActionCall, Block, Effect, Host, InferRequest, Session, TurnView};

/// A host that scripts the model's reply, so the example runs without weights.
struct Scripted;

impl Host for Scripted {
    fn complete(&mut self, _request: &InferRequest) -> String {
        // Send `request.prompt` to your runtime and return its raw text.
        r#"{"action":"ack"}"#.to_string()
    }

    fn context(&mut self, _turn: &TurnView) -> Vec<Block> {
        Vec::new()
    }

    fn try_fast(&mut self, _text: &str) -> Option<Effect> {
        None
    }

    fn act(&mut self, _call: &ActionCall) -> Effect {
        Effect::say("acknowledged")
    }
}

fn main() -> Result<(), neap::Error> {
    let catalog = r#"
[persona]
text = "Reply with one JSON object."

[fallback]
text = "I didn't catch that."

[[action]]
name = "ack"
description = "Acknowledge the message"
reply = "handler"
fallback = true
"#;

    let compiled = Arc::new(compile(catalog)?);
    let mut session = Session::new(compiled);
    let (effect, trace) = session.run(&mut Scripted, "say hello")?;

    println!("{} ({})", effect.reply, trace.finished_at);
    Ok(())
}
