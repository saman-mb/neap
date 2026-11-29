use std::sync::Arc;

use oneturn::{compile, ActionCall, Block, Effect, Host, InferRequest, Session, TurnView};

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(text) = args.next() else {
        eprintln!("usage: counter <text>");
        std::process::exit(2);
    };
    if args.next().is_some() {
        eprintln!("usage: counter <text>");
        std::process::exit(2);
    }
    match run_turn(&text) {
        Ok((reply, _)) => println!("{reply}"),
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

fn catalog_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../catalogs/counter.toml")
}

fn run_turn(text: &str) -> Result<(String, CounterHost), String> {
    let raw = std::fs::read_to_string(catalog_path()).map_err(|err| err.to_string())?;
    let compiled = Arc::new(compile(&raw).map_err(|err| err.to_string())?);
    let mut session = Session::new(compiled);
    let mut host = CounterHost::default();
    let (effect, _) = session
        .run(&mut host, text)
        .map_err(|err| err.to_string())?;
    Ok((effect.reply, host))
}

#[derive(Default)]
struct CounterHost {
    counter: i64,
    user_text: String,
    completes: u32,
}

impl Host for CounterHost {
    fn complete(&mut self, _req: &InferRequest) -> String {
        self.completes += 1;
        // Script the model from the user utterance. The counter block always contains a digit.
        if let Some(step) = first_integer(&self.user_text) {
            format!(r#"{{"action":"increment","step":{step}}}"#)
        } else {
            r#"{"action":"answer","reply":"ok"}"#.to_string()
        }
    }

    fn context(&mut self, turn: &TurnView) -> Vec<Block> {
        self.user_text = turn.user_text.to_string();
        vec![Block::pinned(format!("Counter: {}.", self.counter))]
    }

    fn try_fast(&mut self, text: &str) -> Option<Effect> {
        self.user_text = text.to_string();
        if text.trim() == "reset" {
            self.counter = 0;
            Some(Effect::say("Reset."))
        } else {
            None
        }
    }

    fn act(&mut self, call: &ActionCall) -> Effect {
        match call.name.as_str() {
            "increment" => {
                let step = call
                    .args
                    .get("step")
                    .and_then(|value| value.as_i64())
                    .unwrap_or(1);
                self.counter += step;
                let n = self.counter;
                Effect::say(format!("Counter is {n}."))
            }
            _ => Effect::say(""),
        }
    }
}

fn first_integer(text: &str) -> Option<i64> {
    let mut digits = String::new();
    for ch in text.chars() {
        if ch.is_ascii_digit() {
            digits.push(ch);
        } else if !digits.is_empty() {
            break;
        }
    }
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_does_not_call_complete() {
        let (reply, host) = run_turn("reset").unwrap();
        assert_eq!(reply, "Reset.");
        assert_eq!(host.completes, 0);
        assert_eq!(host.counter, 0);
    }

    #[test]
    fn add_two_increments_counter() {
        let (reply, host) = run_turn("add 2").unwrap();
        assert_eq!(reply, "Counter is 2.");
        assert_eq!(host.counter, 2);
        assert_eq!(host.completes, 1);
    }
}
