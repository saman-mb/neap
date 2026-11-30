use std::collections::VecDeque;
use std::sync::Arc;

use serde_json::Value;

use crate::catalog::{Compiled, FieldType, ReplyKind, Risk};
use crate::error::Error;
use crate::host::{ActionCall, Effect, FastCheck, Host, InferRequest, TurnView};
use crate::memory::fold;
use crate::pack::pack;
use crate::salvage::salvage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug)]
pub enum Step {
    Done(Effect, Trace),
    NeedModel { resume: Resume },
}

#[derive(Debug, Clone, Copy)]
pub enum Resume {
    First,
    Repair,
}

#[derive(Debug)]
pub struct Trace {
    pub finished_at: &'static str,
    pub repair: bool,
    pub prompt_chars: usize,
    pub cache_prefix_bytes: usize,
    pub salvage_notes: Vec<&'static str>,
}

struct RingEntry {
    role: Role,
    text: String,
}

#[derive(Clone, Copy)]
enum Phase {
    Idle,
    Waiting { repair: bool },
}

pub struct Session {
    compiled: Arc<Compiled>,
    checks: Vec<Box<dyn FastCheck>>,
    ring: VecDeque<RingEntry>,
    memory: String,
    phase: Phase,
    buf: String,
    cache_prefix_bytes: usize,
    user_text: String,
    last_notes: Vec<&'static str>,
}

impl Session {
    pub fn new(compiled: Arc<Compiled>) -> Self {
        Self {
            compiled,
            checks: Vec::new(),
            ring: VecDeque::with_capacity(32),
            memory: String::new(),
            phase: Phase::Idle,
            buf: String::new(),
            cache_prefix_bytes: 0,
            user_text: String::new(),
            last_notes: Vec::new(),
        }
    }

    pub fn push_fast_check(&mut self, check: Box<dyn FastCheck>) {
        self.checks.push(check);
    }

    pub fn memory(&self) -> &str {
        &self.memory
    }

    pub fn set_memory(&mut self, memory: String) {
        self.memory = memory;
    }

    /// Hydrate the recent-turn ring on app launch. Replaces any existing ring
    /// and keeps the newest 32 entries; compaction resumes on later pushes.
    pub fn seed_recent(&mut self, entries: &[(Role, String)]) {
        self.ring.clear();
        let skip = entries.len().saturating_sub(32);
        for (role, text) in entries.iter().skip(skip) {
            self.ring.push_back(RingEntry {
                role: *role,
                text: text.clone(),
            });
        }
    }

    /// The packed prompt for the turn currently waiting on the model. Empty
    /// when the session is idle or finished a fast-path turn.
    pub fn prompt(&self) -> &str {
        &self.buf
    }

    pub fn start(&mut self, host: &mut dyn Host, text: &str) -> Result<Step, Error> {
        if matches!(self.phase, Phase::Waiting { .. }) {
            return Err(Error::WaitingForModel);
        }
        let text = text.trim();
        if text.is_empty() {
            self.cache_prefix_bytes = 0;
            self.last_notes.clear();
            return Ok(Step::Done(
                Effect::say(""),
                Trace {
                    finished_at: "fast",
                    repair: false,
                    prompt_chars: 0,
                    cache_prefix_bytes: 0,
                    salvage_notes: Vec::new(),
                },
            ));
        }
        self.user_text = text.to_string();
        let mut chosen = None;
        for check in &mut self.checks {
            if let Some(effect) = check.check(text) {
                chosen = Some(effect);
                break;
            }
        }
        if let Some(effect) = chosen {
            return self.finish_fast(effect);
        }
        if let Some(effect) = host.try_fast(text) {
            return self.finish_fast(effect);
        }
        let keep = if self.compiled.repeat_user_in_recent {
            self.compiled.max_recent_turns.saturating_sub(1)
        } else {
            self.compiled.max_recent_turns
        };
        let mut recent = self.recent_before_push(keep);
        self.push_ring(Role::User, text.to_string());
        if self.compiled.repeat_user_in_recent {
            recent.push((Role::User, text.to_string()));
        }
        let blocks = host.context(&TurnView {
            user_text: text,
            memory: &self.memory,
        });
        let packed = pack(
            &self.compiled,
            &blocks,
            &self.memory,
            &recent,
            text,
            &mut self.buf,
        );
        self.cache_prefix_bytes = packed.cache_prefix_bytes;
        self.last_notes.clear();
        self.phase = Phase::Waiting { repair: false };
        Ok(Step::NeedModel {
            resume: Resume::First,
        })
    }

    pub fn resume(&mut self, host: &mut dyn Host, model_output: &str) -> Result<Step, Error> {
        let repair = match self.phase {
            Phase::Idle => return Err(Error::NothingToResume),
            Phase::Waiting { repair } => repair,
        };
        match salvage(&self.compiled, model_output) {
            Ok(salvaged) => {
                self.last_notes = salvaged.notes;
                match validate(&self.compiled, &salvaged.value) {
                    Ok(mut call) => match host.validate(&mut call) {
                        Ok(()) => self.dispatch(host, &call, repair),
                        Err(reason) => self.validation_failed(host, reason),
                    },
                    Err(reason) => self.validation_failed(host, reason),
                }
            }
            Err(reason) => {
                self.last_notes.clear();
                self.validation_failed(host, reason)
            }
        }
    }

    pub fn run(&mut self, host: &mut dyn Host, text: &str) -> Result<(Effect, Trace), Error> {
        let mut step = self.start(host, text)?;
        for _ in 0..2 {
            match step {
                Step::Done(effect, trace) => return Ok((effect, trace)),
                Step::NeedModel { .. } => {
                    let output = host.complete(&self.infer_request());
                    step = self.resume(host, &output)?;
                }
            }
        }
        match step {
            Step::Done(effect, trace) => Ok((effect, trace)),
            Step::NeedModel { .. } => unreachable!("at most one repair"),
        }
    }

    pub fn infer_request(&self) -> InferRequest<'_> {
        InferRequest {
            prompt: &self.buf,
            cache_prefix_bytes: self.cache_prefix_bytes,
            max_output_tokens: self.compiled.max_output_tokens,
            grammar: None,
            stop: Some("}"),
            repair: matches!(self.phase, Phase::Waiting { repair: true }),
        }
    }

    fn recent_before_push(&self, keep: usize) -> Vec<(Role, String)> {
        let skip = self.ring.len().saturating_sub(keep);
        self.ring
            .iter()
            .skip(skip)
            .map(|entry| (entry.role, entry.text.clone()))
            .collect()
    }

    fn push_ring(&mut self, role: Role, text: String) {
        if self.ring.len() >= 32 {
            self.compact(true);
            if self.ring.len() >= 32 {
                self.fold_front(1);
            }
        }
        self.ring.push_back(RingEntry { role, text });
    }

    fn compact(&mut self, force: bool) {
        let excess = self
            .ring
            .len()
            .saturating_sub(self.compiled.max_recent_turns);
        if excess == 0 {
            return;
        }
        if !force && excess < self.compiled.compaction_after_turns {
            return;
        }
        self.fold_front(excess);
    }

    fn fold_front(&mut self, count: usize) {
        let drained: Vec<RingEntry> = self.ring.drain(..count).collect();
        let user_texts = drained
            .into_iter()
            .filter(|entry| entry.role == Role::User)
            .map(|entry| entry.text)
            .collect::<Vec<_>>();
        self.memory = fold(&self.memory, &user_texts, self.compiled.compaction_chars);
    }

    fn finish_fast(&mut self, effect: Effect) -> Result<Step, Error> {
        self.push_ring(Role::User, self.user_text.clone());
        self.push_ring(Role::Assistant, effect.reply.clone());
        self.compact(false);
        self.cache_prefix_bytes = 0;
        self.last_notes.clear();
        self.phase = Phase::Idle;
        Ok(Step::Done(
            effect,
            Trace {
                finished_at: "fast",
                repair: false,
                prompt_chars: 0,
                cache_prefix_bytes: 0,
                salvage_notes: Vec::new(),
            },
        ))
    }

    fn validation_failed(&mut self, host: &mut dyn Host, reason: String) -> Result<Step, Error> {
        let repairing = matches!(self.phase, Phase::Waiting { repair: true });
        if !repairing {
            self.buf.push_str(&format!(
                "\nPrevious output failed validation ({reason}). {}",
                self.compiled.repair_footer
            ));
            self.phase = Phase::Waiting { repair: true };
            return Ok(Step::NeedModel {
                resume: Resume::Repair,
            });
        }
        let effect = self.fallback_effect(host);
        self.finish(effect, "fallback")
    }

    fn fallback_effect(&self, host: &mut dyn Host) -> Effect {
        host.fallback().unwrap_or_else(|| {
            Effect::say(self.compiled.fallback_text.clone())
        })
    }

    fn dispatch(
        &mut self,
        host: &mut dyn Host,
        call: &ActionCall,
        repair: bool,
    ) -> Result<Step, Error> {
        let (risk, reply_mode) = self
            .compiled
            .action(&call.name)
            .map(|action| (action.risk, action.reply))
            .expect("validate only returns known actions");
        // Write actions dispatch only when the first model response parsed,
        // unless the host opts in to repairing writes.
        if risk == Risk::Write && repair && !self.compiled.writes_after_repair {
            let effect = self.fallback_effect(host);
            return self.finish(effect, "fallback");
        }
        let guard_on = self.compiled.guard;
        let model_reply = call
            .args
            .get("reply")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty());
        let Effect { reply: act_reply, ui } = host.act(call);
        // Handler always speaks `act`. A non-empty `act` reply also replaces a model sentence.
        // Guard runs only when the spoken sentence is the model's.
        let spoken = if reply_mode == ReplyKind::Handler || !act_reply.is_empty() {
            act_reply
        } else {
            match model_reply {
                Some(text) => {
                    if guard_on && !host.guard(&self.user_text, text) {
                        let effect = self.fallback_effect(host);
                        return self.finish(effect, "fallback");
                    }
                    text.to_string()
                }
                None => act_reply,
            }
        };
        self.finish(Effect { reply: spoken, ui }, "dispatch")
    }

    fn finish(&mut self, effect: Effect, finished_at: &'static str) -> Result<Step, Error> {
        let repair = matches!(self.phase, Phase::Waiting { repair: true });
        self.push_ring(Role::Assistant, effect.reply.clone());
        self.compact(false);
        let notes = self.last_notes.clone();
        // The repair line is appended to `buf`, so the trace counts that buffer.
        let prompt_chars = self.buf.chars().count();
        let cache_prefix_bytes = self.cache_prefix_bytes;
        self.phase = Phase::Idle;
        Ok(Step::Done(
            effect,
            Trace {
                finished_at,
                repair,
                prompt_chars,
                cache_prefix_bytes,
                salvage_notes: notes,
            },
        ))
    }
}

fn validate(compiled: &Compiled, value: &Value) -> Result<ActionCall, String> {
    let obj = value
        .as_object()
        .ok_or_else(|| "expected a JSON object".to_string())?;
    let action_key = compiled.action_key();
    let name = match obj.get(action_key) {
        Some(Value::String(name)) => name.clone(),
        Some(_) => return Err(format!("{action_key} type")),
        None => return Err(format!("missing {action_key}")),
    };
    let Some(action) = compiled.action(&name) else {
        return Err("unknown action".to_string());
    };
    for field in &action.fields {
        match obj.get(&field.name) {
            None if field.required => return Err(format!("missing {}", field.name)),
            None => {}
            Some(Value::Null) => return Err(format!("null {}", field.name)),
            Some(item) if !type_ok(field.ty, item) => {
                return Err(format!("{} type", field.name));
            }
            Some(_) => {}
        }
    }
    let mut args = value.clone();
    if let Some(map) = args.as_object_mut() {
        map.remove(action_key);
    }
    Ok(ActionCall { name, args })
}

fn type_ok(ty: FieldType, value: &Value) -> bool {
    match ty {
        FieldType::String => value.is_string(),
        FieldType::Bool => value.is_boolean(),
        FieldType::Array => value.is_array(),
        FieldType::Object => value.is_object(),
        FieldType::Number => value.is_number(),
        FieldType::Integer => value.as_number().is_some_and(is_whole_number),
    }
}

fn is_whole_number(number: &serde_json::Number) -> bool {
    if number.is_i64() || number.is_u64() {
        return true;
    }
    match number.as_f64() {
        Some(value) if value.is_finite() => {
            value.fract() == 0.0 && value >= i64::MIN as f64 && value <= i64::MAX as f64
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::compile;
    use crate::host::Host;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Call {
        prompt: String,
        cache_prefix_bytes: usize,
        max_output_tokens: u32,
        grammar: Option<String>,
        stop: Option<String>,
        repair: bool,
    }

    struct Script {
        outputs: VecDeque<String>,
        calls: Vec<Call>,
        acts: Vec<String>,
        fast: Option<Effect>,
        fast_calls: u32,
        context_calls: u32,
        guard_calls: Vec<(String, String)>,
        guard_ok: bool,
        act_effect: Effect,
        validate_failures: usize,
        validate_reply: Option<String>,
        fallback: Option<Effect>,
    }

    impl Default for Script {
        fn default() -> Self {
            Self {
                outputs: VecDeque::new(),
                calls: Vec::new(),
                acts: Vec::new(),
                fast: None,
                fast_calls: 0,
                context_calls: 0,
                guard_calls: Vec::new(),
                guard_ok: true,
                act_effect: Effect::say("acted"),
                validate_failures: 0,
                validate_reply: None,
                fallback: None,
            }
        }
    }

    impl Host for Script {
        fn complete(&mut self, req: &InferRequest) -> String {
            self.calls.push(Call {
                prompt: req.prompt.to_string(),
                cache_prefix_bytes: req.cache_prefix_bytes,
                max_output_tokens: req.max_output_tokens,
                grammar: req.grammar.map(str::to_string),
                stop: req.stop.map(str::to_string),
                repair: req.repair,
            });
            self.outputs.pop_front().unwrap_or_else(|| "{}".to_string())
        }

        fn context(&mut self, _turn: &TurnView) -> Vec<crate::Block> {
            self.context_calls += 1;
            Vec::new()
        }

        fn try_fast(&mut self, _text: &str) -> Option<Effect> {
            self.fast_calls += 1;
            self.fast.clone()
        }

        fn act(&mut self, call: &ActionCall) -> Effect {
            self.acts.push(call.name.clone());
            self.act_effect.clone()
        }

        fn validate(&mut self, call: &mut ActionCall) -> Result<(), String> {
            if let Some(reply) = &self.validate_reply {
                call.args["reply"] = Value::String(reply.clone());
            }
            if self.validate_failures > 0 {
                self.validate_failures -= 1;
                Err("nested field".to_string())
            } else {
                Ok(())
            }
        }

        fn fallback(&mut self) -> Option<Effect> {
            self.fallback.clone()
        }

        fn guard(&mut self, user: &str, reply: &str) -> bool {
            self.guard_calls.push((user.to_string(), reply.to_string()));
            self.guard_ok
        }
    }

    struct HitCheck {
        hits: Arc<AtomicUsize>,
        effect: Option<Effect>,
    }

    impl FastCheck for HitCheck {
        fn check(&mut self, _text: &str) -> Option<Effect> {
            self.hits.fetch_add(1, Ordering::SeqCst);
            self.effect.clone()
        }
    }

    fn fixture_text() -> String {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../catalogs/counter.toml");
        std::fs::read_to_string(path).unwrap()
    }

    fn open(text: &str) -> (Session, Arc<Compiled>) {
        let compiled = Arc::new(compile(text).unwrap());
        let session = Session::new(Arc::clone(&compiled));
        (session, compiled)
    }

    fn counter_session() -> (Session, Arc<Compiled>) {
        open(&fixture_text())
    }

    const READ_CATALOG: &str = r#"
[persona]
text = "P"
[fallback]
text = "nope"
[[action]]
name = "lookup"
description = "Look up a value"
risk = "read"
reply = "handler"
[[action]]
name = "answer"
description = "Speak when nothing fits"
reply = "model"
fallback = true
fields = [{ name = "reply", type = "string", required = true }]
"#;

    #[test]
    fn fuzzy_action_name_dispatches() {
        let (mut session, _) = counter_session();
        let mut host = Script::default();
        host.outputs
            .push_back(r#"{"action":"incrment","step":2}"#.to_string());
        let (effect, trace) = session.run(&mut host, "add 2").unwrap();
        assert_eq!(trace.finished_at, "dispatch");
        assert_eq!(host.acts, vec!["increment"]);
        assert_eq!(effect.reply, "acted");
    }

    #[test]
    fn empty_input_does_not_call_host() {
        let (mut session, _) = counter_session();
        let mut host = Script::default();
        let (effect, trace) = session.run(&mut host, "   ").unwrap();
        assert_eq!(effect.reply, "");
        assert_eq!(trace.finished_at, "fast");
        assert!(!trace.repair);
        assert_eq!(trace.prompt_chars, 0);
        assert_eq!(trace.cache_prefix_bytes, 0);
        assert!(host.calls.is_empty());
        assert_eq!(host.fast_calls, 0);
        assert_eq!(host.context_calls, 0);
        assert!(host.acts.is_empty());
    }

    #[test]
    fn fast_check_beats_the_model() {
        let (mut session, _) = counter_session();
        let hits = Arc::new(AtomicUsize::new(0));
        session.push_fast_check(Box::new(HitCheck {
            hits: Arc::clone(&hits),
            effect: Some(Effect::say("quick")),
        }));
        let mut host = Script::default();
        let (effect, trace) = session.run(&mut host, "hello there").unwrap();
        assert_eq!(effect.reply, "quick");
        assert_eq!(trace.finished_at, "fast");
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert!(host.calls.is_empty());
        assert_eq!(host.fast_calls, 0);
    }

    #[test]
    fn try_fast_runs_after_checks() {
        let (mut session, _) = counter_session();
        let hits = Arc::new(AtomicUsize::new(0));
        session.push_fast_check(Box::new(HitCheck {
            hits: Arc::clone(&hits),
            effect: None,
        }));
        let mut host = Script {
            fast: Some(Effect::say("fast-path")),
            ..Default::default()
        };
        let (effect, trace) = session.run(&mut host, "hello there").unwrap();
        assert_eq!(effect.reply, "fast-path");
        assert_eq!(trace.finished_at, "fast");
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(host.fast_calls, 1);
        assert!(host.calls.is_empty());
    }

    #[test]
    fn handler_reply_used_for_write() {
        let (mut session, _) = counter_session();
        let mut host = Script {
            act_effect: Effect::say("from-handler"),
            ..Default::default()
        };
        host.outputs
            .push_back(r#"{"action":"increment","step":2,"reply":"from-model"}"#.to_string());
        let (effect, trace) = session.run(&mut host, "add two").unwrap();
        assert_eq!(effect.reply, "from-handler");
        assert_eq!(host.acts, vec!["increment".to_string()]);
        assert_eq!(host.calls.len(), 1);
        assert!(!host.calls[0].repair);
        assert!(!trace.repair);
        assert_eq!(trace.finished_at, "dispatch");
        assert_eq!(trace.prompt_chars, host.calls[0].prompt.chars().count());
    }

    #[test]
    fn model_reply_used_for_answer_and_act_still_called() {
        let (mut session, _) = counter_session();
        let mut host = Script {
            act_effect: Effect::say(""),
            ..Default::default()
        };
        host.outputs
            .push_back(r#"{"action":"answer","reply":"from-model"}"#.to_string());
        let (effect, trace) = session.run(&mut host, "what now").unwrap();
        assert_eq!(effect.reply, "from-model");
        assert_eq!(host.acts, vec!["answer".to_string()]);
        assert_eq!(trace.finished_at, "dispatch");
        assert!(!trace.repair);
    }

    #[test]
    fn act_reply_overrides_model_reply() {
        let (mut session, _) = counter_session();
        let mut host = Script {
            act_effect: Effect::say("from-app"),
            ..Default::default()
        };
        host.outputs
            .push_back(r#"{"action":"answer","reply":"from-model"}"#.to_string());
        let (effect, _) = session.run(&mut host, "what now").unwrap();
        assert_eq!(effect.reply, "from-app");
        assert_eq!(host.acts, vec!["answer".to_string()]);
    }

    #[test]
    fn invalid_then_repair_then_read_dispatches() {
        let (mut session, compiled) = open(READ_CATALOG);
        let mut host = Script {
            act_effect: Effect::say("found"),
            ..Default::default()
        };
        host.outputs.push_back("not json".to_string());
        host.outputs.push_back(r#"{"action":"lookup"}"#.to_string());
        let (effect, trace) = session.run(&mut host, "find it").unwrap();
        assert_eq!(effect.reply, "found");
        assert_eq!(host.acts, vec!["lookup".to_string()]);
        assert!(trace.repair);
        assert_eq!(trace.finished_at, "dispatch");
        assert_eq!(host.calls.len(), 2);
        assert!(!host.calls[0].repair);
        assert!(host.calls[1].repair);
        assert_eq!(host.calls[0].grammar, None);
        assert_eq!(host.calls[0].stop.as_deref(), Some("}"));
        assert_eq!(
            host.calls[0].cache_prefix_bytes,
            compiled.cache_prefix().len()
        );
        assert_eq!(
            host.calls[1].cache_prefix_bytes,
            host.calls[0].cache_prefix_bytes
        );
        let prefix = compiled.cache_prefix();
        assert_eq!(
            &host.calls[0].prompt.as_bytes()[..prefix.len()],
            prefix.as_bytes()
        );
        assert_eq!(
            &host.calls[1].prompt.as_bytes()[..prefix.len()],
            prefix.as_bytes()
        );
        assert!(host.calls[1]
            .prompt
            .contains("Previous output failed validation"));
        assert_eq!(host.calls[0].max_output_tokens, compiled.max_output_tokens);
        assert_eq!(trace.prompt_chars, host.calls[1].prompt.chars().count());
        assert!(trace.prompt_chars > host.calls[0].prompt.chars().count());
    }

    #[test]
    fn write_valid_only_after_repair_does_not_dispatch() {
        let (mut session, _) = counter_session();
        let mut host = Script::default();
        host.outputs.push_back("not json".to_string());
        host.outputs
            .push_back(r#"{"action":"increment","step":3}"#.to_string());
        let (effect, trace) = session.run(&mut host, "add three").unwrap();
        assert!(host.acts.is_empty());
        assert_eq!(effect.reply, "I didn't catch that.");
        assert!(trace.repair);
        assert_eq!(trace.finished_at, "fallback");
        assert_eq!(host.calls.len(), 2);
        assert!(host.calls[1].repair);
    }

    #[test]
    fn two_invalids_speak_fallback_text() {
        let (mut session, _) = counter_session();
        let mut host = Script::default();
        host.outputs.push_back("nope".to_string());
        host.outputs
            .push_back("```json\n{\"action\":\"nope\"}\n```".to_string());
        let (effect, trace) = session.run(&mut host, "hello there").unwrap();
        assert_eq!(trace.finished_at, "fallback");
        assert!(trace.repair);
        assert!(host.acts.is_empty());
        assert_eq!(effect.reply, "I didn't catch that.");
        assert_eq!(trace.salvage_notes, vec!["fence"]);
    }

    #[test]
    fn guard_rejection_replaces_model_sentence() {
        let text = r#"
[persona]
text = "P"
[pipeline]
guard = true
[fallback]
text = "nope"
[[action]]
name = "answer"
description = "Speak"
reply = "model"
fallback = true
fields = [{ name = "reply", type = "string", required = true }]
"#;
        let (mut session, _) = open(text);
        let mut host = Script {
            guard_ok: false,
            act_effect: Effect::say(""),
            ..Default::default()
        };
        host.outputs
            .push_back(r#"{"action":"answer","reply":"secret"}"#.to_string());
        let (effect, _) = session.run(&mut host, "hello there").unwrap();
        assert_eq!(effect.reply, "nope");
        assert_eq!(
            host.guard_calls,
            vec![("hello there".to_string(), "secret".to_string())]
        );
        assert_eq!(host.acts, vec!["answer".to_string()]);
        assert_eq!(host.calls.len(), 1);
    }

    #[test]
    fn resume_without_start_errors() {
        let (mut session, _) = counter_session();
        let mut host = Script::default();
        let err = session.resume(&mut host, "{}").unwrap_err();
        assert_eq!(err, Error::NothingToResume);
    }

    #[test]
    fn start_while_waiting_errors() {
        let (mut session, _) = counter_session();
        let mut host = Script::default();
        let step = session.start(&mut host, "hello there").unwrap();
        assert!(matches!(
            step,
            Step::NeedModel {
                resume: Resume::First
            }
        ));
        let err = session.start(&mut host, "again").unwrap_err();
        assert_eq!(err, Error::WaitingForModel);
        assert!(host.calls.is_empty());
        let step = session
            .resume(&mut host, r#"{"action":"answer","reply":"ok"}"#)
            .unwrap();
        assert!(matches!(step, Step::Done(_, _)));
    }

    #[test]
    fn set_memory_appears_as_prior_memory() {
        let (mut session, _) = counter_session();
        session.set_memory("stored-memory-line".to_string());
        assert_eq!(session.memory(), "stored-memory-line");
        let mut host = Script::default();
        host.outputs
            .push_back(r#"{"action":"answer","reply":"ok"}"#.to_string());
        session.run(&mut host, "hello there").unwrap();
        assert!(host.calls[0]
            .prompt
            .contains("PriorMemory: stored-memory-line\n"));
    }

    #[test]
    fn run_performs_the_repair_itself() {
        let (mut session, _) = open(READ_CATALOG);
        let mut host = Script {
            act_effect: Effect::say("found"),
            ..Default::default()
        };
        host.outputs.push_back("garbage".to_string());
        host.outputs.push_back(r#"{"action":"lookup"}"#.to_string());
        let (effect, trace) = session.run(&mut host, "find it").unwrap();
        assert_eq!(effect.reply, "found");
        assert!(trace.repair);
        assert_eq!(host.calls.len(), 2);
        assert!(host.calls[1].repair);
        assert!(host.calls[1]
            .prompt
            .contains("Previous output failed validation"));
        assert!(host.calls[1].prompt.ends_with("Return ONLY valid JSON."));
    }

    #[test]
    fn compaction_folds_user_text_not_assistant_text() {
        let text = r#"
[persona]
text = "P"
[budget]
max_recent_turns = 2
compaction_after_turns = 2
compaction_chars = 200
[fallback]
text = "fb"
[[action]]
name = "answer"
description = "Speak a reply"
reply = "handler"
fallback = true
fields = [{ name = "reply", type = "string", required = true }]
"#;
        let (mut session, _) = open(text);
        let mut host = Script {
            act_effect: Effect::say("ASSISTANT-REPLY-ZZZZ"),
            ..Default::default()
        };
        host.outputs
            .push_back(r#"{"action":"answer","reply":"ignored"}"#.to_string());
        host.outputs
            .push_back(r#"{"action":"answer","reply":"ignored"}"#.to_string());
        session.run(&mut host, "purchase apples").unwrap();
        assert_eq!(session.memory(), "");
        session.run(&mut host, "purchase bananas").unwrap();
        assert_eq!(session.memory(), "purchase apples");
        assert!(!session.memory().contains("ASSISTANT"));
        assert!(!session.memory().contains("bananas"));
    }

    #[test]
    fn host_validation_failure_triggers_one_repair() {
        let (mut session, _) = open(READ_CATALOG);
        let mut host = Script {
            act_effect: Effect::say("found"),
            validate_failures: 1,
            ..Default::default()
        };
        host.outputs.push_back(r#"{"action":"lookup"}"#.to_string());
        host.outputs.push_back(r#"{"action":"lookup"}"#.to_string());
        let (effect, trace) = session.run(&mut host, "find it").unwrap();
        assert_eq!(effect.reply, "found");
        assert!(trace.repair);
        assert_eq!(host.calls.len(), 2);
        assert_eq!(host.acts, vec!["lookup"]);
    }

    #[test]
    fn host_validation_can_rewrite_args_before_dispatch() {
        let (mut session, _) = open(READ_CATALOG);
        let mut host = Script {
            act_effect: Effect::say(""),
            validate_reply: Some("normalized".to_string()),
            ..Default::default()
        };
        host.outputs
            .push_back(r#"{"action":"answer","reply":"raw"}"#.to_string());
        let (effect, _) = session.run(&mut host, "talk to me").unwrap();
        assert_eq!(effect.reply, "normalized");
    }

    #[test]
    fn host_fallback_runs_after_two_invalid_outputs() {
        let (mut session, _) = counter_session();
        let mut host = Script {
            fallback: Some(Effect::say("domain fallback")),
            ..Default::default()
        };
        host.outputs.push_back("garbage".to_string());
        host.outputs.push_back("still garbage".to_string());
        let (effect, trace) = session.run(&mut host, "hello").unwrap();
        assert_eq!(effect.reply, "domain fallback");
        assert_eq!(trace.finished_at, "fallback");
        assert!(host.acts.is_empty());
    }

    #[test]
    fn seed_recent_controls_the_prompt() {
        let (mut session, _) = open(READ_CATALOG);
        session.seed_recent(&[
            (Role::User, "SEED-USER".to_string()),
            (Role::Assistant, "SEED-BOT".to_string()),
        ]);
        let mut host = Script {
            act_effect: Effect::say("found"),
            ..Default::default()
        };
        host.outputs.push_back(r#"{"action":"lookup"}"#.to_string());
        session.run(&mut host, "CURRENT-MARKER").unwrap();
        let prompt = &host.calls[0].prompt;
        assert!(prompt.contains("Recent:\nuser: SEED-USER\nassistant: SEED-BOT\n"));
        assert!(prompt.contains("User: CURRENT-MARKER\n"));
        assert_eq!(prompt.matches("CURRENT-MARKER").count(), 1);
    }

    #[test]
    fn repeat_user_in_recent_appends_the_current_turn() {
        let text = r#"
[persona]
text = "P"
[pipeline]
repeat_user_in_recent = true
[fallback]
text = "fb"
[[action]]
name = "answer"
description = "Speak"
reply = "handler"
fallback = true
fields = [{ name = "reply", type = "string", required = true }]
"#;
        let (mut session, _) = open(text);
        session.seed_recent(&[
            (Role::User, "SEED-ONE".to_string()),
            (Role::Assistant, "SEED-TWO".to_string()),
            (Role::User, "SEED-THREE".to_string()),
        ]);
        let mut host = Script::default();
        host.outputs
            .push_back(r#"{"action":"answer","reply":"ok"}"#.to_string());
        session.run(&mut host, "CURRENT-MARKER").unwrap();
        let prompt = &host.calls[0].prompt;
        assert!(prompt.contains("Recent:\nuser: SEED-ONE\nassistant: SEED-TWO\nuser: SEED-THREE\nuser: CURRENT-MARKER\n"));
        assert_eq!(prompt.matches("CURRENT-MARKER").count(), 2);
    }

    #[test]
    fn write_after_repair_can_be_enabled() {
        let text = r#"
[persona]
text = "P"
[pipeline]
writes_after_repair = true
[fallback]
text = "fb"
[[action]]
name = "increment"
description = "Add to the counter"
risk = "write"
reply = "handler"
fields = [{ name = "step", type = "integer" }]
[[action]]
name = "answer"
description = "Speak when nothing fits"
reply = "model"
fallback = true
fields = [{ name = "reply", type = "string", required = true }]
"#;
        let (mut session, _) = open(text);
        let mut host = Script::default();
        host.outputs.push_back("garbage".to_string());
        host.outputs
            .push_back(r#"{"action":"increment","step":2}"#.to_string());
        let (effect, trace) = session.run(&mut host, "add two").unwrap();
        assert_eq!(effect.reply, "acted");
        assert_eq!(host.acts, vec!["increment"]);
        assert!(trace.repair);
    }

    #[test]
    fn intent_action_key_dispatches() {
        let text = r#"
[persona]
text = "P"
[pipeline]
action_key = "intent"
[fallback]
text = "fb"
[[action]]
name = "update_item"
description = "Edit an item"
fields = [{ name = "action", type = "string" }]
[[action]]
name = "answer"
description = "Speak"
reply = "model"
fallback = true
fields = [{ name = "reply", type = "string", required = true }]
"#;
        let (mut session, _) = open(text);
        let mut host = Script::default();
        host.outputs
            .push_back(r#"{"intent":"update_item","action":"delete"}"#.to_string());
        session.run(&mut host, "remove the banana").unwrap();
        assert_eq!(host.acts, vec!["update_item"]);
    }
}
