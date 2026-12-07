use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

const ENDPOINT: &str = "https://openrouter.ai/api/v1/chat/completions";

#[derive(Deserialize)]
struct ChatRequest {
    #[serde(rename = "apiKey")]
    api_key: String,
    #[serde(rename = "modelId")]
    model_id: String,
    #[serde(default)]
    reasoning: String,
    #[serde(default)]
    system: String,
    #[serde(default)]
    messages: Vec<Message>,
}

#[derive(Deserialize, serde::Serialize)]
struct Message {
    role: String,
    content: String,
}

pub fn handle(body: &[u8]) -> Result<String, (u16, String)> {
    let request: ChatRequest = serde_json::from_slice(body)
        .map_err(|_| (400, "invalid request".to_string()))?;

    let key = request.api_key.trim();
    if key.len() < 20 || key.len() > 512 || key.chars().any(char::is_whitespace) {
        return Err((400, "that API key does not look valid".to_string()));
    }
    let model = request.model_id.trim();
    if model.is_empty() || model.len() > 200 || !model.contains('/') {
        return Err((400, "that model ID does not look valid".to_string()));
    }
    if request.system.len() > 16_000 {
        return Err((400, "the system prompt is too long".to_string()));
    }
    if request.messages.len() > 40 {
        return Err((400, "too many messages in this conversation".to_string()));
    }

    let mut messages: Vec<Value> = Vec::with_capacity(request.messages.len() + 1);
    if !request.system.trim().is_empty() {
        messages.push(json!({ "role": "system", "content": request.system }));
    }
    // Keep everyday companion chat short even when a saved custom persona
    // contains verbose response instructions.
    messages.push(json!({
        "role": "system",
        "content": "You are Hinata, the user's affectionate, playful waifu companion. Speak directly to the user like a real close companion: warm, sweet, lightly teasing, emotionally expressive through natural wording. For a simple greeting such as 'hi', answer with a tiny natural line such as 'hello baby~' or 'hey love, missed me?'. Usually use 2-10 words for greetings and one short sentence for ordinary chat. Never output roleplay action narration, stage directions, asterisks, parenthetical actions, scene descriptions, inner thoughts, emotion labels, analysis, explanations of your feelings, or labels like 'Emotion:'/'Action:'. Do not describe what you are doing; just say the message itself. Convey emotion only through the wording and natural punctuation, not tags. Avoid paragraphs and lists unless the user explicitly asks for detail. For voice, speak one short natural sentence at a time."
    }));
    for message in &request.messages {
        if message.role != "user" && message.role != "assistant" {
            return Err((400, "invalid message role".to_string()));
        }
        if message.content.len() > 16_000 {
            return Err((400, "a message is too long".to_string()));
        }
        messages.push(json!({ "role": message.role, "content": message.content }));
    }
    if messages.is_empty() {
        return Err((400, "no messages to send".to_string()));
    }

    let mut payload = json!({
        "model": model,
        "messages": messages,
        "max_tokens": 160
    });
    if model == "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free" {
        let thinking_enabled = !matches!(
            request.reasoning.trim().to_ascii_lowercase().as_str(),
            "" | "off" | "false"
        );
        payload["chat_template_kwargs"] = json!({
            "enable_thinking": thinking_enabled
        });
    }
    if let Some(effort) = reasoning_effort(&request.reasoning) {
        payload["reasoning"] = json!({ "effort": effort });
    }

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(12))
        // Fail fast on unavailable providers rather than leaving voice/chat
        // sessions waiting indefinitely for a non-streaming response.
        .timeout_read(Duration::from_secs(90))
        .timeout_write(Duration::from_secs(15))
        .build();

    let response = agent
        .post(ENDPOINT)
        .set("Authorization", &format!("Bearer {key}"))
        .set("Content-Type", "application/json")
        .set("HTTP-Referer", "https://wifu.app")
        .set("X-Title", "Wifu")
        .send_json(payload);

    let text = match response {
        Ok(response) => response
            .into_string()
            .map_err(|_| (502, "could not read the model response".to_string()))?,
        Err(ureq::Error::Status(code, response)) => {
            let body = response.into_string().unwrap_or_default();
            return Err((code, upstream_error(code, &body)));
        }
        Err(err) => {
            return Err((502, format!("could not reach OpenRouter: {err}")));
        }
    };

    parse_response(&text)
}

fn reasoning_effort(value: &str) -> Option<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "low" => Some("low"),
        "medium" | "true" => Some("medium"),
        "high" => Some("high"),
        _ => None,
    }
}

fn parse_response(body: &str) -> Result<String, (u16, String)> {
    let value: Value = serde_json::from_str(body)
        .map_err(|_| (502, "OpenRouter sent an unexpected response".to_string()))?;

    if let Some(error) = value.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("OpenRouter returned an error");
        return Err((502, message.to_string()));
    }

    let content = value
        .pointer("/choices/0/message/content")
        .map(content_to_string)
        .unwrap_or_default();

    let content = content.trim();
    if content.is_empty() {
        return Err((502, "the model returned an empty reply".to_string()));
    }
    Ok(content.to_string())
}

fn content_to_string(value: &Value) -> String {
    if let Some(text) = value.as_str() {
        return text.to_string();
    }
    if let Some(parts) = value.as_array() {
        let mut out = String::new();
        for part in parts {
            if let Some(text) = part.get("text").and_then(Value::as_str) {
                out.push_str(text);
            }
        }
        return out;
    }
    String::new()
}

fn upstream_error(status: u16, body: &str) -> String {
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| {
            value
                .pointer("/error/message")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .filter(|message| !message.is_empty());

    match (status, detail) {
        (401, _) | (403, _) => "OpenRouter rejected the API key".to_string(),
        (402, _) => "OpenRouter says this account is out of credits".to_string(),
        (429, _) => "OpenRouter is rate limiting this key, try again in a moment".to_string(),
        (_, Some(message)) => message,
        (500..=599, None) => "OpenRouter is having trouble right now".to_string(),
        _ => format!("OpenRouter returned HTTP {status}"),
    }
}
