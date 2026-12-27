//! The cleanup services. Every one speaks the OpenAI chat-completions format,
//! so adding another is one more entry here.

use serde_json::{json, Value};

pub struct Provider {
    pub id: &'static str,
    pub label: &'static str,
    /// The request goes to `{base_url}/chat/completions`.
    pub base_url: &'static str,
    /// A small, fast model: cleanup is a short edit, not a conversation.
    pub model: &'static str,
    pub requires_key: bool,
    /// The page where a person creates a key.
    pub key_url: Option<&'static str>,
}

pub const PROVIDERS: [Provider; 5] = [
    Provider {
        id: "deepseek",
        label: "DeepSeek",
        base_url: "https://api.deepseek.com",
        model: "deepseek-v4-flash",
        requires_key: true,
        key_url: Some("https://platform.deepseek.com/api_keys"),
    },
    Provider {
        id: "openai",
        label: "OpenAI",
        base_url: "https://api.openai.com/v1",
        model: "gpt-4o-mini",
        requires_key: true,
        key_url: Some("https://platform.openai.com/api-keys"),
    },
    Provider {
        id: "groq",
        label: "Groq",
        base_url: "https://api.groq.com/openai/v1",
        model: "llama-3.1-8b-instant",
        requires_key: true,
        key_url: Some("https://console.groq.com/keys"),
    },
    Provider {
        id: "openrouter",
        label: "OpenRouter",
        base_url: "https://openrouter.ai/api/v1",
        model: "openai/gpt-4o-mini",
        requires_key: true,
        key_url: Some("https://openrouter.ai/keys"),
    },
    Provider {
        id: "custom",
        label: "Custom (OpenAI-compatible)",
        base_url: "",
        model: "",
        // A local server such as Ollama or LM Studio needs no key.
        requires_key: false,
        key_url: None,
    },
];

pub fn find(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|provider| provider.id == id)
}

/// The list the Settings screen shows.
pub fn public_list() -> Value {
    PROVIDERS
        .iter()
        .map(|provider| {
            json!({
                "id": provider.id,
                "label": provider.label,
                "baseUrl": provider.base_url,
                "model": provider.model,
                "requiresApiKey": provider.requires_key,
                "keyDoc": provider.key_url.map(|_| format!("key-{}", provider.id)),
            })
        })
        .collect()
}

/// One request, ready to be sent.
#[derive(Debug)]
pub struct Request {
    pub provider: &'static str,
    pub endpoint: String,
    pub model: String,
    pub key: String,
    extra: Value,
}

/// `Err` is the reason cleanup is skipped, together with the provider.
pub fn prepare(
    llm: &Value,
    ignore_enabled: bool,
) -> Result<Request, (Option<&'static str>, &'static str)> {
    let text = |name: &str| llm[name].as_str().unwrap_or("").trim().to_string();
    let provider = find(llm["provider"].as_str().unwrap_or(""));
    let id = provider.map(|provider| provider.id);
    if !ignore_enabled && llm["enabled"] != true {
        return Err((id, "disabled"));
    }
    let provider = provider.ok_or((None, "unsupported-provider"))?;
    let key = text("apiKey");
    if provider.requires_key && key.is_empty() {
        return Err((id, "missing-key"));
    }
    let or = |saved: String, preset: &str| if saved.is_empty() { preset.to_string() } else { saved };
    let base = or(text("baseUrl"), provider.base_url);
    let base = base.trim_end_matches('/');
    let model = or(text("model"), provider.model);
    if base.is_empty() || model.is_empty() {
        return Err((id, "not-configured"));
    }
    Ok(Request {
        provider: provider.id,
        endpoint: format!("{base}/chat/completions"),
        model,
        key,
        extra: if provider.id == "deepseek" {
            json!({ "thinking": { "type": "disabled" } })
        } else {
            json!({})
        },
    })
}

impl Request {
    pub fn body(&self, instruction: &str, text: &str) -> Value {
        let mut body = json!({
            "model": self.model,
            "messages": [
                { "role": "system", "content": instruction },
                { "role": "user", "content": text },
            ],
            "stream": false,
            "temperature": 0,
        });
        if let (Some(body), Some(extra)) = (body.as_object_mut(), self.extra.as_object()) {
            body.extend(extra.clone());
        }
        body
    }
}

pub fn failure_for_status(status: u16) -> &'static str {
    match status {
        429 => "rate-limit",
        401 | 403 => "unauthorized",
        404 => "not-found",
        _ => "http-error",
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub total: u64,
}

/// The cleaned text out of an answer, or why it cannot be used.
pub fn read_answer(body: &Value) -> Result<(String, Usage), &'static str> {
    let bad = "malformed-response";
    let choice = &body["choices"][0];
    let text = choice["message"]["content"].as_str().unwrap_or("").trim();
    if text.is_empty() || choice["finish_reason"] != "stop" {
        return Err(bad);
    }
    // Some compatible servers leave usage out. That is not a failure.
    let Some(usage) = body.get("usage") else {
        return Ok((text.into(), Usage::default()));
    };
    let count = |name: &str| usage[name].as_u64().ok_or(bad);
    let usage = Usage {
        input: count("prompt_tokens")?,
        output: count("completion_tokens")?,
        total: count("total_tokens")?,
    };
    if usage.total != usage.input + usage.output {
        return Err(bad);
    }
    Ok((text.into(), usage))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(patch: Value) -> Value {
        let mut llm = json!({ "provider": "deepseek", "apiKey": "k", "baseUrl": "", "model": "", "enabled": true });
        llm.as_object_mut().unwrap().extend(patch.as_object().unwrap().clone());
        llm
    }

    #[test]
    fn builds_the_request() {
        let request = prepare(&config(json!({})), false).unwrap();
        assert_eq!(request.endpoint, "https://api.deepseek.com/chat/completions");
        let body = request.body("rules", "words");
        assert_eq!(body["thinking"]["type"], "disabled");
        assert_eq!(body["temperature"], 0);
        assert_eq!(body["messages"][1]["content"], "words");

        let own = json!({ "provider": "custom", "apiKey": "", "baseUrl": "http://localhost:11434/v1/", "model": "m" });
        let request = prepare(&config(own), false).unwrap();
        assert_eq!(request.endpoint, "http://localhost:11434/v1/chat/completions");
    }

    #[test]
    fn says_why_it_is_skipped() {
        let reason = |patch, ignore| prepare(&config(patch), ignore).unwrap_err().1;
        assert_eq!(reason(json!({ "enabled": false }), false), "disabled");
        assert_eq!(reason(json!({ "apiKey": " " }), false), "missing-key");
        assert_eq!(reason(json!({ "enabled": false, "apiKey": "" }), true), "missing-key");
        assert_eq!(reason(json!({ "provider": "nope" }), false), "unsupported-provider");
        assert_eq!(reason(json!({ "provider": "custom" }), false), "not-configured");
    }

    #[test]
    fn reads_answers_strictly() {
        let answer = |content: &str, finish: &str| json!({
            "choices": [{ "message": { "content": content }, "finish_reason": finish }],
            "usage": { "prompt_tokens": 5, "completion_tokens": 2, "total_tokens": 7 },
        });
        let (text, usage) = read_answer(&answer(" Hello. ", "stop")).unwrap();
        assert_eq!((text.as_str(), usage.total), ("Hello.", 7));
        assert!(read_answer(&answer("Hel", "length")).is_err());
        assert!(read_answer(&answer("", "stop")).is_err());
        assert!(read_answer(&json!({ "error": "x" })).is_err());
        let mut wrong = answer("Hi", "stop");
        wrong["usage"]["total_tokens"] = json!(9);
        assert!(read_answer(&wrong).is_err());
        wrong.as_object_mut().unwrap().remove("usage");
        assert!(read_answer(&wrong).is_ok());
    }
}
