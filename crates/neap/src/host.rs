use crate::block::Block;

/// The host must finish `complete` before the next `start` or `resume`.
pub struct InferRequest<'a> {
    pub prompt: &'a str,
    pub cache_prefix_bytes: usize,
    pub max_output_tokens: u32,
    pub grammar: Option<&'a str>, // always None in v0.1
    pub stop: Option<&'a str>,    // always Some("}")
    pub repair: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActionCall {
    pub name: String,
    pub args: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Effect {
    pub reply: String,
    pub ui: Vec<String>,
}

impl Effect {
    pub fn say(reply: impl Into<String>) -> Self {
        Self {
            reply: reply.into(),
            ui: Vec::new(),
        }
    }
}

pub struct TurnView<'a> {
    pub user_text: &'a str,
    pub memory: &'a str,
}

pub trait Host {
    fn complete(&mut self, req: &InferRequest) -> String;
    fn context(&mut self, turn: &TurnView) -> Vec<Block>;
    fn try_fast(&mut self, text: &str) -> Option<Effect>;
    fn act(&mut self, call: &ActionCall) -> Effect;
    fn guard(&mut self, user: &str, reply: &str) -> bool {
        let _ = (user, reply);
        true
    }
}

pub trait FastCheck: Send {
    fn check(&mut self, text: &str) -> Option<Effect>;
}
