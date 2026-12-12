//! Talking to the node gateway: request bodies for the two wire formats the
//! gateway serves (Messages-style for Claude models, Responses-style for the
//! others), the streaming (SSE) parser, prompt caching breakpoints, context
//! budgeting with automatic compaction, and the assistant's memory suggestions.
use crate::record::Usage;
use serde_json::{json, Value};

// ---------------------------------------------------------------- models

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wire {
    /// `POST {anthropic base}/v1/messages`
    Messages,
    /// `POST {openai base}/responses`
    Responses,
    /// `POST {openai base}/chat/completions` (DeepSeek, Gemini, Qwen, GLM, Kimi, xAI, Mistral, etc.)
    ChatCompletions,
}

pub fn wire_for(model: &str) -> Wire {
    let m = model.to_ascii_lowercase();
    if m.starts_with("claude-") || m.starts_with("claude/") || m == "claude" {
        return Wire::Messages;
    }
    if m.starts_with("codex/") {
        return Wire::Responses;
    }
    let base = m.strip_prefix("openai/").unwrap_or(&m);
    if base.starts_with("gpt-")
        || ["o1", "o3", "o4"].iter().any(|f| base == *f || base.starts_with(&format!("{f}-")))
    {
        Wire::Responses
    } else {
        Wire::ChatCompletions
    }
}

/// Context window (tokens) used for budgeting; conservative where unknown.
pub fn context_limit(model: &str) -> u64 {
    let m = model.to_ascii_lowercase();
    let base = m.rsplit('/').next().unwrap_or(&m);
    if m.starts_with("claude") || base.starts_with("claude") {
        200_000
    } else if base.starts_with("gpt-5") || m.contains("codex") {
        272_000
    } else if base.starts_with("gpt-4.1") || m.starts_with("gemini/") || base.starts_with("gemini-") {
        1_000_000
    } else {
        128_000
    }
}

pub fn max_output(model: &str) -> u64 {
    if wire_for(model) == Wire::Messages {
        16_000
    } else {
        32_000
    }
}

// ---------------------------------------------------------------- prompt

#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub name: String,
    pub mime: String,
    /// Base64 data for images; for text files the file's text.
    pub data: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Turn {
    /// user | assistant
    pub role: String,
    pub text: String,
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Prompt {
    /// The conversation's own system prompt.
    pub system: String,
    /// Memory notes (when memory is on).
    pub memory: Vec<String>,
    pub memory_enabled: bool,
    /// Summary of older turns (after compaction).
    pub summary: String,
    pub turns: Vec<Turn>,
}

pub fn is_image(mime: &str) -> bool {
    matches!(mime, "image/png" | "image/jpeg" | "image/gif" | "image/webp")
}

/// Rough token estimate: ~4 ASCII characters per token, ~1 token per other character.
pub fn estimate_text(s: &str) -> u64 {
    let (mut ascii, mut other) = (0u64, 0u64);
    for c in s.chars() {
        if c.is_ascii() {
            ascii += 1
        } else {
            other += 1
        }
    }
    ascii / 4 + other + 1
}

pub fn estimate_turn(t: &Turn) -> u64 {
    let mut n = estimate_text(&t.text) + 4;
    for p in &t.parts {
        n += if is_image(&p.mime) { 1_600 } else { estimate_text(&p.data) + estimate_text(&p.name) + 8 };
    }
    n
}

pub const MEMORY_INSTRUCTION: &str = "Memory: the user keeps a short list of notes for you that carries across conversations (shown below when there are any). \
If, in this conversation, the user states a lasting preference or a fact about themselves or their work that would clearly help in future conversations, \
you may suggest saving it by ending your reply with one extra line exactly in the form [[remember: <a short note in the user's language>]]. \
At most one suggestion per reply, only for genuinely lasting information, never for secrets, passwords or keys. The user confirms or dismisses it; do not otherwise mention this mechanism.";

/// The full system text: the conversation's prompt, memory, and the summary of older turns.
pub fn system_text(p: &Prompt) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !p.system.trim().is_empty() {
        parts.push(p.system.trim().to_string());
    }
    if p.memory_enabled {
        let mut m = MEMORY_INSTRUCTION.to_string();
        if !p.memory.is_empty() {
            m.push_str("\n\nNotes the user asked you to remember:\n");
            for n in &p.memory {
                m.push_str(&format!("- {}\n", n.replace('\n', " ")));
            }
        }
        parts.push(m);
    }
    if !p.summary.trim().is_empty() {
        parts.push(format!("Summary of the earlier part of this conversation (older messages were condensed to fit the model's context):\n{}", p.summary.trim()));
    }
    parts.join("\n\n")
}

pub fn estimate_prompt(p: &Prompt) -> u64 {
    estimate_text(&system_text(p)) + p.turns.iter().map(estimate_turn).sum::<u64>()
}

fn file_block_text(p: &Part) -> String {
    format!("File: {}\n```\n{}\n```", p.name, p.data)
}

/// Same-role neighbours merged, empty assistant turns dropped, starts with a user turn.
fn normalize(turns: &[Turn]) -> Vec<Turn> {
    let mut out: Vec<Turn> = Vec::new();
    for t in turns {
        if t.role == "assistant" && t.text.trim().is_empty() {
            continue;
        }
        if out.is_empty() && t.role != "user" {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.role == t.role => {
                if !t.text.is_empty() {
                    if !last.text.is_empty() {
                        last.text.push_str("\n\n");
                    }
                    last.text.push_str(&t.text);
                }
                last.parts.extend(t.parts.iter().cloned());
            }
            _ => out.push(t.clone()),
        }
    }
    out
}

/// Prompt caching: below this many (estimated) tokens a cache entry is not
/// worth writing (and providers ignore it).
pub const CACHE_MIN_TOKENS: u64 = 2_048;

/// Messages-style body. With `cache`, the system block (when large) and the
/// last block of the newest turn carry `cache_control`, so each request reads
/// the previous turn's cached prefix and writes the new one.
pub fn messages_body(model: &str, p: &Prompt, cache: bool) -> Value {
    let turns = normalize(&p.turns);
    let sys = system_text(p);
    let total = estimate_prompt(p);
    let use_cache = cache && total >= CACHE_MIN_TOKENS;
    let mut messages: Vec<Value> = Vec::new();
    for t in &turns {
        let mut blocks: Vec<Value> = Vec::new();
        for part in &t.parts {
            if is_image(&part.mime) {
                blocks.push(json!({"type":"image","source":{"type":"base64","media_type":part.mime,"data":part.data}}));
            } else {
                blocks.push(json!({"type":"text","text":file_block_text(part)}));
            }
        }
        if !t.text.is_empty() || blocks.is_empty() {
            blocks.push(json!({"type":"text","text": if t.text.is_empty() { " " } else { &t.text }}));
        }
        messages.push(json!({"role": t.role, "content": blocks}));
    }
    if use_cache {
        if let Some(last) = messages.last_mut().and_then(|m| m["content"].as_array_mut()).and_then(|b| b.last_mut()) {
            last["cache_control"] = json!({"type":"ephemeral"});
        }
    }
    let mut body = json!({"model": model, "max_tokens": max_output(model), "stream": true, "messages": messages});
    if !sys.is_empty() {
        let mut block = json!({"type":"text","text": sys});
        if use_cache && estimate_text(&sys) >= 1_024 {
            block["cache_control"] = json!({"type":"ephemeral"});
        }
        body["system"] = json!([block]);
    }
    body
}

/// Responses-style body (prefix caching is automatic on that side).
pub fn responses_body(model: &str, p: &Prompt) -> Value {
    let turns = normalize(&p.turns);
    let mut input: Vec<Value> = Vec::new();
    for t in &turns {
        let mut content: Vec<Value> = Vec::new();
        if t.role == "user" {
            for part in &t.parts {
                if is_image(&part.mime) {
                    content.push(json!({"type":"input_image","image_url": format!("data:{};base64,{}", part.mime, part.data)}));
                } else {
                    content.push(json!({"type":"input_text","text": file_block_text(part)}));
                }
            }
            if !t.text.is_empty() || content.is_empty() {
                content.push(json!({"type":"input_text","text": t.text}));
            }
        } else {
            content.push(json!({"type":"output_text","text": t.text}));
        }
        input.push(json!({"role": t.role, "content": content}));
    }
    let mut body = json!({"model": model, "stream": true, "store": false, "input": input});
    let sys = system_text(p);
    if !sys.is_empty() {
        body["instructions"] = json!(sys);
    }
    body
}

/// OpenAI Chat Completions body for all other gateway models (Gemini, DeepSeek,
/// Qwen, GLM, Kimi, xAI, Mistral, Groq, custom providers).
pub fn chat_completions_body(model: &str, p: &Prompt) -> Value {
    let turns = normalize(&p.turns);
    let mut messages: Vec<Value> = Vec::new();
    let sys = system_text(p);
    if !sys.is_empty() {
        messages.push(json!({"role": "system", "content": sys}));
    }
    for t in &turns {
        if t.role == "user" && !t.parts.is_empty() {
            let mut content: Vec<Value> = Vec::new();
            for part in &t.parts {
                if is_image(&part.mime) {
                    content.push(json!({"type": "image_url", "image_url": {"url": format!("data:{};base64,{}", part.mime, part.data)}}));
                } else {
                    content.push(json!({"type": "text", "text": file_block_text(part)}));
                }
            }
            if !t.text.is_empty() || content.is_empty() {
                content.push(json!({"type": "text", "text": t.text}));
            }
            messages.push(json!({"role": "user", "content": content}));
        } else {
            messages.push(json!({"role": t.role, "content": t.text}));
        }
    }
    json!({
        "model": model,
        "stream": true,
        "stream_options": {"include_usage": true},
        "messages": messages
    })
}

// ---------------------------------------------------------------- streaming

/// Incremental Server-Sent Events parser (handles any chunking, CRLF, multi-line data, comments).
#[derive(Default)]
pub struct SseParser {
    buf: Vec<u8>,
    event: String,
    data: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SseEvent {
    pub event: String,
    pub data: String,
}

impl SseParser {
    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        while let Some(nl) = self.buf.iter().position(|b| *b == b'\n') {
            let mut line: Vec<u8> = self.buf.drain(..=nl).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            let line = String::from_utf8_lossy(&line).into_owned();
            if line.is_empty() {
                if !self.data.is_empty() || !self.event.is_empty() {
                    out.push(SseEvent { event: std::mem::take(&mut self.event), data: std::mem::take(&mut self.data).join("\n") });
                }
                continue;
            }
            if line.starts_with(':') {
                continue;
            }
            let (field, value) = match line.find(':') {
                Some(i) => (&line[..i], line[i + 1..].strip_prefix(' ').unwrap_or(&line[i + 1..])),
                None => (line.as_str(), ""),
            };
            match field {
                "event" => self.event = value.to_string(),
                "data" => self.data.push(value.to_string()),
                _ => {}
            }
        }
        out
    }

    /// Flushes a final event that was not followed by a blank line.
    pub fn finish(&mut self) -> Vec<SseEvent> {
        let mut out = self.push(b"\n");
        if !self.data.is_empty() {
            out.push(SseEvent { event: std::mem::take(&mut self.event), data: std::mem::take(&mut self.data).join("\n") });
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    Text(String),
    Usage(Usage),
    Done(String),
    Error(String),
}

fn u(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}

/// Maps one SSE event of the given wire format to stream events.
pub fn interpret(wire: Wire, ev: &SseEvent, usage: &mut Usage) -> Vec<StreamEvent> {
    let data = ev.data.trim();
    if data.is_empty() || data == "[DONE]" {
        return vec![];
    }
    let Ok(v) = serde_json::from_str::<Value>(data) else { return vec![] };
    let kind = if ev.event.is_empty() { v["type"].as_str().unwrap_or("").to_string() } else { ev.event.clone() };
    let mut out = Vec::new();
    match wire {
        Wire::Messages => match kind.as_str() {
            "message_start" => {
                let us = &v["message"]["usage"];
                usage.input = u(&us["input_tokens"]);
                usage.cache_write = u(&us["cache_creation_input_tokens"]);
                usage.cache_read = u(&us["cache_read_input_tokens"]);
                usage.output = u(&us["output_tokens"]);
            }
            "content_block_delta" => {
                if v["delta"]["type"] == "text_delta" {
                    if let Some(t) = v["delta"]["text"].as_str() {
                        out.push(StreamEvent::Text(t.to_string()));
                    }
                }
            }
            "message_delta" => {
                let us = &v["usage"];
                if us.is_object() {
                    usage.output = u(&us["output_tokens"]).max(usage.output);
                    // Some relays report input usage only here.
                    if usage.input == 0 {
                        usage.input = u(&us["input_tokens"]);
                    }
                    if usage.cache_read == 0 {
                        usage.cache_read = u(&us["cache_read_input_tokens"]);
                    }
                    if usage.cache_write == 0 {
                        usage.cache_write = u(&us["cache_creation_input_tokens"]);
                    }
                }
                if let Some(r) = v["delta"]["stop_reason"].as_str() {
                    out.push(StreamEvent::Usage(usage.clone()));
                    out.push(StreamEvent::Done(r.to_string()));
                }
            }
            "error" => out.push(StreamEvent::Error(v["error"]["message"].as_str().unwrap_or("error").to_string())),
            _ => {}
        },
        Wire::Responses => match kind.as_str() {
            "response.output_text.delta" => {
                if let Some(t) = v["delta"].as_str() {
                    out.push(StreamEvent::Text(t.to_string()));
                }
            }
            "response.completed" | "response.incomplete" => {
                let us = &v["response"]["usage"];
                usage.input = u(&us["input_tokens"]);
                usage.output = u(&us["output_tokens"]);
                usage.cache_read = u(&us["input_tokens_details"]["cached_tokens"]);
                out.push(StreamEvent::Usage(usage.clone()));
                out.push(StreamEvent::Done(if kind == "response.completed" { "end_turn".into() } else { v["response"]["incomplete_details"]["reason"].as_str().unwrap_or("incomplete").to_string() }));
            }
            "response.failed" => out.push(StreamEvent::Error(v["response"]["error"]["message"].as_str().unwrap_or("failed").to_string())),
            "error" => out.push(StreamEvent::Error(v["message"].as_str().or(v["error"]["message"].as_str()).unwrap_or("error").to_string())),
            _ => {}
        },
        Wire::ChatCompletions => {
            if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
                let msg = err["message"].as_str().or(err.as_str()).unwrap_or("error").to_string();
                out.push(StreamEvent::Error(msg));
                return out;
            }
            let us = &v["usage"];
            if us.is_object() {
                let pi = u(&us["prompt_tokens"]);
                let co = u(&us["completion_tokens"]);
                let cr = u(&us["prompt_tokens_details"]["cached_tokens"])
                    .max(u(&us["prompt_cache_hit_tokens"]));
                if pi > 0 { usage.input = pi; }
                if co > 0 { usage.output = co; }
                if cr > 0 { usage.cache_read = cr; }
                out.push(StreamEvent::Usage(usage.clone()));
            }
            if let Some(choice) = v["choices"].as_array().and_then(|c| c.first()) {
                if let Some(t) = choice["delta"]["content"].as_str().filter(|s| !s.is_empty()) {
                    out.push(StreamEvent::Text(t.to_string()));
                }
                if let Some(reason) = choice["finish_reason"].as_str().filter(|r| !r.is_empty()) {
                    if *usage != Usage::default() {
                        out.push(StreamEvent::Usage(usage.clone()));
                    }
                    out.push(StreamEvent::Done(if reason == "stop" { "end_turn".into() } else { reason.to_string() }));
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------- compaction

/// Start compacting when the prompt reaches this share of the context window.
pub const COMPACT_AT: f64 = 0.75;
/// After compaction the recent turns kept verbatim stay under this share.
pub const KEEP_SHARE: f64 = 0.35;

/// Given per-turn token estimates (oldest first) and the fixed overhead, returns
/// how many of the oldest turns to fold into the summary, or None when the
/// prompt fits. Always keeps the newest two turns verbatim.
pub fn plan_compaction(turn_tokens: &[u64], overhead: u64, limit: u64) -> Option<usize> {
    let total: u64 = overhead + turn_tokens.iter().sum::<u64>();
    if (total as f64) < COMPACT_AT * limit as f64 || turn_tokens.len() <= 2 {
        return None;
    }
    let budget = (KEEP_SHARE * limit as f64) as u64;
    let mut kept = 0u64;
    let mut keep = 0usize;
    for (i, t) in turn_tokens.iter().enumerate().rev() {
        if keep >= 2 && kept + t > budget {
            return Some(i + 1);
        }
        kept += t;
        keep += 1;
    }
    None
}

pub const SUMMARY_SYSTEM: &str = "You condense conversations. Write a faithful, compact summary of the conversation below so that it can replace the original messages: \
keep the user's goals, decisions, constraints, facts, names, numbers, code identifiers and open questions; drop pleasantries. \
Write in the conversation's main language. Use short paragraphs or bullet points, at most about 800 words. Output only the summary.";

/// The transcript to summarize (previous summary first), cut from the oldest end to `max_tokens`.
pub fn summary_request_text(previous: &str, turns: &[Turn], max_tokens: u64) -> String {
    let mut lines: Vec<String> = Vec::new();
    for t in turns {
        let mut s = format!("[{}] {}", t.role, t.text);
        for p in &t.parts {
            if is_image(&p.mime) {
                s.push_str(&format!("\n(image: {})", p.name));
            } else {
                s.push_str(&format!("\n(file {}):\n{}", p.name, p.data));
            }
        }
        lines.push(s);
    }
    let mut total: u64 = estimate_text(previous) + lines.iter().map(|l| estimate_text(l)).sum::<u64>();
    while total > max_tokens && !lines.is_empty() {
        total -= estimate_text(&lines.remove(0));
    }
    let mut out = String::new();
    if !previous.trim().is_empty() {
        out.push_str("Earlier summary:\n");
        out.push_str(previous.trim());
        out.push_str("\n\nConversation continues:\n");
    }
    out.push_str(&lines.join("\n\n"));
    out
}

// ---------------------------------------------------------------- memory suggestions

/// Splits `[[remember: …]]` lines off a reply: (text without them, suggestions).
pub fn split_memory_proposals(text: &str) -> (String, Vec<String>) {
    let mut keep: Vec<&str> = Vec::new();
    let mut found = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if let Some(inner) = l.strip_prefix("[[remember:").and_then(|r| r.strip_suffix("]]")) {
            let note = inner.trim();
            if !note.is_empty() && note.chars().count() <= 300 {
                found.push(note.to_string());
            }
            continue;
        }
        keep.push(line);
    }
    let mut clean = keep.join("\n");
    while clean.ends_with('\n') {
        clean.pop();
    }
    (clean, found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(role: &str, text: &str) -> Turn {
        Turn { role: role.into(), text: text.into(), parts: vec![] }
    }

    #[test]
    fn sse_any_chunking() {
        let raw = "event: message_start\r\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":12,\"cache_read_input_tokens\":3000,\"cache_creation_input_tokens\":5}}}\r\n\r\n: ping\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"你好\"}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\" world\"}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":7}}\n\n";
        let bytes = raw.as_bytes();
        for size in [1usize, 2, 3, 7, 64, bytes.len()] {
            let mut p = SseParser::default();
            let mut usage = Usage::default();
            let mut evs = Vec::new();
            for c in bytes.chunks(size) {
                for e in p.push(c) {
                    evs.extend(interpret(Wire::Messages, &e, &mut usage));
                }
            }
            for e in p.finish() {
                evs.extend(interpret(Wire::Messages, &e, &mut usage));
            }
            let text: String = evs.iter().filter_map(|e| if let StreamEvent::Text(t) = e { Some(t.as_str()) } else { None }).collect();
            assert_eq!(text, "你好 world", "chunk {size}");
            assert!(evs.contains(&StreamEvent::Done("end_turn".into())));
            assert_eq!(usage, Usage { input: 12, output: 7, cache_read: 3000, cache_write: 5 });
        }
    }

    #[test]
    fn sse_multiline_and_errors() {
        let mut p = SseParser::default();
        let evs = p.push(b"data: a\ndata: b\n\nevent: error\ndata: {\"type\":\"error\",\"error\":{\"message\":\"overloaded\"}}\n\n");
        assert_eq!(evs[0].data, "a\nb");
        let mut us = Usage::default();
        assert_eq!(interpret(Wire::Messages, &evs[1], &mut us), vec![StreamEvent::Error("overloaded".into())]);
        // A last event without the blank line is still delivered.
        let mut p = SseParser::default();
        assert!(p.push(b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"x\"}").is_empty());
        let e = p.finish();
        assert_eq!(interpret(Wire::Responses, &e[0], &mut us), vec![StreamEvent::Text("x".into())]);
    }

    #[test]
    fn responses_stream() {
        let raw = "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"Hi\"}\n\nevent: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":100,\"output_tokens\":2,\"input_tokens_details\":{\"cached_tokens\":64}}}}\n\ndata: [DONE]\n\n";
        let mut p = SseParser::default();
        let mut us = Usage::default();
        let evs: Vec<StreamEvent> = p.push(raw.as_bytes()).iter().flat_map(|e| interpret(Wire::Responses, e, &mut us)).collect();
        assert_eq!(evs[0], StreamEvent::Text("Hi".into()));
        assert_eq!(us.cache_read, 64);
        assert_eq!(evs.last(), Some(&StreamEvent::Done("end_turn".into())));
    }

    #[test]
    fn bodies_and_caching() {
        let long = "word ".repeat(4000);
        let p = Prompt {
            system: "Be precise.".into(),
            memory: vec!["prefers metric units".into()],
            memory_enabled: true,
            summary: String::new(),
            turns: vec![
                Turn { role: "user".into(), text: long.clone(), parts: vec![Part { name: "a.png".into(), mime: "image/png".into(), data: "AAAA".into() }, Part { name: "n.txt".into(), mime: "text/plain".into(), data: "notes".into() }] },
                turn("assistant", ""),
                turn("user", "and more"),
                turn("assistant", "ok"),
                turn("user", "last question"),
            ],
        };
        let b = messages_body("claude-sonnet-x", &p, true);
        let msgs = b["messages"].as_array().unwrap();
        // The empty assistant turn is dropped and the two user turns merged.
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[0]["content"][0]["type"], "image");
        assert!(msgs[0]["content"][1]["text"].as_str().unwrap().starts_with("File: n.txt"));
        let last = msgs[2]["content"].as_array().unwrap().last().unwrap();
        assert_eq!(last["cache_control"]["type"], "ephemeral");
        let sys = b["system"][0]["text"].as_str().unwrap();
        assert!(sys.contains("Be precise.") && sys.contains("prefers metric units") && sys.contains("[[remember:"));
        assert_eq!(b["stream"], true);
        // Short conversations carry no cache breakpoints.
        let short = Prompt { turns: vec![turn("user", "hi")], ..Default::default() };
        assert!(!messages_body("claude-x", &short, true).to_string().contains("cache_control"));
        assert!(messages_body("claude-x", &short, true).get("system").is_none());
        // Responses format.
        let r = responses_body("gpt-5", &p);
        assert_eq!(r["input"][0]["content"][0]["type"], "input_image");
        assert!(r["input"][0]["content"][0]["image_url"].as_str().unwrap().starts_with("data:image/png;base64,"));
        assert_eq!(r["input"][1]["content"][0]["type"], "output_text");
        assert!(r["instructions"].as_str().unwrap().contains("Be precise."));
        assert_eq!(wire_for("claude-opus-4"), Wire::Messages);
        assert_eq!(wire_for("claude/sonnet"), Wire::Messages);
        assert_eq!(wire_for("gpt-5-codex"), Wire::Responses);
        assert_eq!(wire_for("codex/gpt-5.3-codex"), Wire::Responses);
        assert_eq!(wire_for("openai/o3"), Wire::Responses);
        assert_eq!(wire_for("deepseek/deepseek-chat"), Wire::ChatCompletions);
        assert_eq!(wire_for("gemini/gemini-2.5-pro"), Wire::ChatCompletions);
        assert_eq!(wire_for("qwen/qwen3-coder"), Wire::ChatCompletions);
        assert_eq!(wire_for("glm/glm-4.5"), Wire::ChatCompletions);
        assert_eq!(wire_for("kimi/kimi-k2"), Wire::ChatCompletions);
        // Chat Completions format.
        let cc = chat_completions_body("deepseek/deepseek-chat", &p);
        assert_eq!(cc["stream"], true);
        assert_eq!(cc["stream_options"]["include_usage"], true);
        assert_eq!(cc["messages"][0]["role"], "system");
        assert!(cc["messages"][0]["content"].as_str().unwrap().contains("Be precise."));
        assert_eq!(cc["messages"][1]["content"][0]["type"], "image_url");
        assert!(cc["messages"][1]["content"][0]["image_url"]["url"].as_str().unwrap().starts_with("data:image/png;base64,"));
        assert_eq!(cc["messages"][2]["role"], "assistant");
        assert_eq!(cc["messages"][2]["content"], "ok");
    }

    #[test]
    fn chat_completions_stream() {
        let raw = concat!(
            r#"data: {"choices":[{"delta":{"content":"你好"},"finish_reason":null}]}"#, "\n\n",
            r#"data: {"choices":[{"delta":{"content":" DeepSeek"},"finish_reason":null}]}"#, "\n\n",
            r#"data: {"choices":[{"delta":{},"finish_reason":"stop"}]}"#, "\n\n",
            r#"data: {"choices":[],"usage":{"prompt_tokens":80,"completion_tokens":12,"prompt_tokens_details":{"cached_tokens":32}}}"#, "\n\n",
            "data: [DONE]\n\n",
        );
        let mut p = SseParser::default();
        let mut us = Usage::default();
        let evs: Vec<StreamEvent> = p.push(raw.as_bytes()).iter().flat_map(|e| interpret(Wire::ChatCompletions, e, &mut us)).collect();
        let text: String = evs.iter().filter_map(|e| if let StreamEvent::Text(t) = e { Some(t.as_str()) } else { None }).collect();
        assert_eq!(text, "你好 DeepSeek");
        assert!(evs.contains(&StreamEvent::Done("end_turn".into())));
        assert_eq!(us, Usage { input: 80, output: 12, cache_read: 32, cache_write: 0 });
    }
}
