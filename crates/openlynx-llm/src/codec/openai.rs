//! Explicit OpenAI wire ↔ typed workload conversion; unsupported fields are rejected.
pub use super::CodecError;
pub(crate) mod cache;
mod ordered;
mod streaming;
pub use streaming::StreamEncoder;
pub mod responses;
use crate::ir::*;
use openlynx_protocol::openai::{chat, embedding, stream};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
fn invalid(message: &str) -> CodecError {
    CodecError(message.into())
}
// Serde maps structurally identical typed leaves, never stores an opaque request.
fn convert<T: Serialize, U: DeserializeOwned>(value: T) -> Result<U, CodecError> {
    Ok(serde_json::from_value(serde_json::to_value(value)?)?)
}
fn model(value: &str) -> Result<(), CodecError> {
    if value.trim().is_empty() {
        Err(invalid("model must be nonempty"))
    } else {
        Ok(())
    }
}
pub fn decode_chat(value: Value) -> Result<ChatRequest, CodecError> {
    let wire: chat::Request = serde_json::from_value(value)?;
    // Check field presence before an empty array is normalized into no items.
    if wire
        .messages
        .iter()
        .any(|m| m.role != chat::Role::Assistant && m.tool_calls.is_some())
    {
        return Err(invalid("tool calls require assistant role"));
    }
    let request = ChatRequest {
        responses_reasoning: None,
        responses_include_encrypted: false,
        gemini_thinking: None,
        anthropic_thinking: None,
        anthropic_cache_control: None,
        model: wire.model,
        messages: wire
            .messages
            .into_iter()
            .map(|m| {
                ordered::decode_message(serde_json::to_value(m)?)
                    .and_then(|v| Ok(serde_json::from_value(v)?))
            })
            .collect::<Result<_, CodecError>>()?,
        stream: wire.stream,
        generation: Generation {
            temperature: wire.temperature,
            max_tokens: wire.max_tokens,
            max_completion_tokens: wire.max_completion_tokens,
            top_p: wire.top_p,
            frequency_penalty: wire.frequency_penalty,
            presence_penalty: wire.presence_penalty,
            seed: wire.seed,
            stop: wire.stop,
            n: wire.n,
            logit_bias: wire.logit_bias,
        },
        openai: Box::new(OpenAiOptions {
            tools: convert(wire.tools)?,
            tool_choice: wire.tool_choice,
            parallel_tool_calls: wire.parallel_tool_calls,
            stream_options: wire.stream_options,
            response_format: wire.response_format,
            modalities: wire.modalities,
            audio: wire.audio,
            prediction: wire.prediction,
            reasoning_effort: wire.reasoning_effort,
            service_tier: wire.service_tier,
            user: wire.user,
            store: wire.store,
            metadata: wire.metadata,
            safety_identifier: wire.safety_identifier,
            prompt_cache_key: wire.prompt_cache_key,
            prompt_cache_retention: wire.prompt_cache_retention,
            prompt_cache_options: wire.prompt_cache_options,
        }),
    };
    validate_chat(&request)?;
    validate_chat_tool_content(&request)?;
    Ok(request)
}
pub(super) fn validate_chat(request: &ChatRequest) -> Result<(), CodecError> {
    model(&request.model)?;
    if request.messages.is_empty() {
        return Err(invalid("messages must be nonempty"));
    }
    if let Some(chat::Prediction::Content {
        content: chat::Content::Parts(parts),
    }) = &request.openai.prediction
        && parts.iter().any(|p| {
            matches!(
                p,
                chat::ContentPart::ImageUrl {
                    prompt_cache_breakpoint: Some(_),
                    ..
                }
            )
        })
    {
        return Err(invalid("prediction cache breakpoints require text content"));
    }
    for tool in request.openai.tools.iter().flatten() {
        let Tool::Function { function, .. } = tool;
        if function.name.trim().is_empty()
            || function.parameters.as_ref().is_some_and(|v| !v.is_object())
        {
            return Err(invalid("function requires a name and object parameters"));
        }
    }
    for message in &request.messages {
        for item in &message.items {
            super::validate_item_metadata(item)?;
        }
        for content in message.items.iter().filter_map(MessageItem::as_content) {
            if let Content::Parts(parts) = content {
                for part in parts {
                    if let ContentPart::ImageUrl { image_url, .. } = part {
                        if !matches!(message.role, Role::User | Role::Tool) {
                            return Err(invalid("images require a user or tool message"));
                        }
                        super::image::source(image_url)?;
                    }
                }
            }
        }
        if message.anthropic_cache_control.is_some() && message.role != Role::Tool {
            return Err(invalid("message cache control requires a tool result"));
        }
        if message.tool_error && message.role != Role::Tool {
            return Err(invalid("tool_error requires a tool result"));
        }
        if message.role == Role::Tool && message.tool_call_id.as_deref().is_none_or(str::is_empty) {
            return Err(invalid("tool messages require tool_call_id"));
        }
        if message.content().is_none()
            && message.tool_calls().next().is_none()
            && message.refusal.is_none()
            && message.audio.is_none()
        {
            return Err(invalid(
                "message requires content, tool calls, refusal or audio",
            ));
        }
        if message.tool_calls().next().is_some() && message.role != Role::Assistant {
            return Err(invalid("tool calls require assistant role"));
        }
    }
    let g = &request.generation;
    if g.temperature
        .is_some_and(|v| !v.is_finite() || !(0.0..=2.0).contains(&v))
        || g.top_p
            .is_some_and(|v| !v.is_finite() || !(0.0..=1.0).contains(&v))
        || [g.frequency_penalty, g.presence_penalty]
            .into_iter()
            .flatten()
            .any(|v| !v.is_finite() || !(-2.0..=2.0).contains(&v))
    {
        return Err(invalid("generation parameter out of range"));
    }
    if [g.max_tokens, g.max_completion_tokens, g.n].contains(&Some(0)) {
        return Err(invalid("token and choice limits must be positive"));
    }
    if request.openai.stream_options.is_some() && !request.stream.unwrap_or(false) {
        return Err(invalid("stream_options requires streaming"));
    }
    Ok(())
}
/// Validate each portable item without imposing Chat's cross-field projection.
/// Only options are returned; this temporary message list is never dispatched.
pub(super) fn encode_portable_options(request: &ChatRequest) -> Result<Value, CodecError> {
    validate_chat(request)?;
    for message in &request.messages {
        let mut metadata = serde_json::to_value(message)?;
        metadata.as_object_mut().unwrap().remove("items");
        let _: chat::Message = serde_json::from_value(metadata)?;
        for item in &message.items {
            if let Some(content) = item.as_content() {
                let _: chat::Content = convert(content)?;
            }
            if let Some(call) = item.as_tool_call() {
                let _: chat::ToolCall = convert(call)?;
            }
        }
    }
    let mut portable = request.clone();
    portable.messages.truncate(1);
    portable.messages[0].items = vec![MessageItem::Content(Content::Text(String::new()))];
    let mut value = encode_chat(&portable)?;
    value.as_object_mut().unwrap().remove("messages");
    Ok(value)
}
pub(super) fn validate_portable_chat(request: &ChatRequest) -> Result<(), CodecError> {
    encode_portable_options(request).map(|_| ())
}

// Chat tool messages accept text only; portable codecs have separate media rules.
fn validate_chat_tool_content(request: &ChatRequest) -> Result<(), CodecError> {
    for message in request.messages.iter().filter(|m| m.role == Role::Tool) {
        for content in message.items.iter().filter_map(MessageItem::as_content) {
            if let Content::Parts(parts) = content
                && parts
                    .iter()
                    .any(|part| !matches!(part, ContentPart::Text { .. }))
            {
                return Err(invalid("Chat tool results require text content"));
            }
        }
    }
    Ok(())
}

pub fn encode_chat(request: &ChatRequest) -> Result<Value, CodecError> {
    validate_chat(request)?;
    validate_chat_tool_content(request)?;
    let reasoning = reasoning_config(request)?;
    if request.responses_include_encrypted
        || reasoning.as_ref().is_some_and(|r| {
            r.effort.is_none()
                || r.summary.is_some()
                || r.generate_summary.is_some()
                || r.context.is_some()
                || r.mode.is_some()
        })
    {
        return Err(invalid(
            "Chat Completions cannot represent Responses reasoning options",
        ));
    }
    if request.gemini_thinking.is_some() {
        return Err(invalid(
            "OpenAI cannot represent Gemini thinking configuration",
        ));
    }
    if request.anthropic_thinking.is_some() {
        return Err(invalid(
            "OpenAI cannot represent Anthropic thinking configuration",
        ));
    }
    if request.anthropic_cache_control.is_some() {
        return Err(invalid(
            "OpenAI cannot represent Anthropic automatic caching",
        ));
    }
    if request.messages.iter().any(|m| m.tool_error) {
        return Err(invalid(
            "OpenAI Chat cannot preserve explicit tool error status",
        ));
    }
    let wire = chat::Request {
        model: request.model.clone(),
        messages: request
            .messages
            .iter()
            .map(|m| {
                ordered::encode_message(serde_json::to_value(m)?)
                    .and_then(|v| Ok(serde_json::from_value(v)?))
            })
            .collect::<Result<_, CodecError>>()?,
        stream: request.stream,
        temperature: request.generation.temperature,
        max_tokens: request.generation.max_tokens,
        max_completion_tokens: request.generation.max_completion_tokens,
        top_p: request.generation.top_p,
        frequency_penalty: request.generation.frequency_penalty,
        presence_penalty: request.generation.presence_penalty,
        seed: request.generation.seed,
        stop: request.generation.stop.clone(),
        n: request.generation.n,
        logit_bias: request.generation.logit_bias.clone(),
        tools: convert(&request.openai.tools)?,
        tool_choice: request.openai.tool_choice.clone(),
        parallel_tool_calls: request.openai.parallel_tool_calls,
        stream_options: request.openai.stream_options.clone(),
        response_format: request.openai.response_format.clone(),
        modalities: request.openai.modalities.clone(),
        audio: request.openai.audio.clone(),
        prediction: request.openai.prediction.clone(),
        reasoning_effort: reasoning.and_then(|r| r.effort),
        service_tier: request.openai.service_tier.clone(),
        user: request.openai.user.clone(),
        store: request.openai.store,
        metadata: request.openai.metadata.clone(),
        safety_identifier: request.openai.safety_identifier.clone(),
        prompt_cache_key: request.openai.prompt_cache_key.clone(),
        prompt_cache_retention: request.openai.prompt_cache_retention,
        prompt_cache_options: request.openai.prompt_cache_options.clone(),
    };
    Ok(serde_json::to_value(wire)?)
}
pub fn decode_embedding(value: Value) -> Result<EmbeddingRequest, CodecError> {
    let wire: embedding::Request = serde_json::from_value(value)?;
    let request: EmbeddingRequest = convert(wire)?;
    validate_embedding(&request)?;
    Ok(request)
}
fn validate_embedding(request: &EmbeddingRequest) -> Result<(), CodecError> {
    model(&request.model)?;
    let empty = match &request.input {
        Input::Text(s) => s.is_empty(),
        Input::Texts(v) => v.is_empty() || v.iter().any(String::is_empty),
        Input::Tokens(v) => v.is_empty(),
        Input::TokenBatches(v) => v.is_empty() || v.iter().any(Vec::is_empty),
    };
    if empty || request.dimensions == Some(0) {
        return Err(invalid("embedding input and dimensions must be nonempty"));
    }
    Ok(())
}
pub fn encode_embedding(request: &EmbeddingRequest) -> Result<Value, CodecError> {
    validate_embedding(request)?;
    let wire: embedding::Request = convert(request)?;
    Ok(serde_json::to_value(wire)?)
}
pub(super) fn validate_output_breakpoints(response: &ChatResponse) -> Result<(), CodecError> {
    for choice in &response.choices {
        for item in &choice.message.items {
            super::validate_item_metadata(item)?;
        }
        if choice.message.tool_calls().any(|c| {
            matches!(
                c,
                ToolCall::Function {
                    anthropic_cache_control: Some(_),
                    ..
                }
            )
        }) {
            return Err(invalid("cache control is not generated output"));
        }
        if choice
            .message
            .items
            .iter()
            .filter_map(MessageItem::as_content)
            .any(|content| {
                matches!(content, Content::Parts(parts) if parts.iter().any(|p| {
                    matches!(
                        p,
                        ContentPart::Text {
                            anthropic_cache_control: Some(_),
                            ..
                        } | ContentPart::ImageUrl {
                            anthropic_cache_control: Some(_),
                            ..
                        } | ContentPart::Text {
                            prompt_cache_breakpoint: Some(_),
                            ..
                        } | ContentPart::ImageUrl {
                            prompt_cache_breakpoint: Some(_),
                            ..
                        }
                    )
                }))
            })
        {
            return Err(invalid(
                "cache breakpoints are input controls, not generated output",
            ));
        }
    }
    Ok(())
}
pub fn decode_chat_response(value: Value) -> Result<ChatResponse, CodecError> {
    let mut wire: chat::Response = serde_json::from_value(value)?;
    if wire.object != "chat.completion" {
        return Err(invalid("expected chat.completion object"));
    }
    if wire
        .choices
        .iter()
        .any(|c| c.message.role != chat::Role::Assistant)
    {
        return Err(invalid("response messages require assistant role"));
    }
    let usage = wire.usage.take().map(cache::decode).transpose()?;
    let mut value = serde_json::to_value(wire)?;
    for choice in value["choices"].as_array_mut().unwrap() {
        choice["message"] = ordered::decode_message(choice["message"].take())?;
    }
    let mut response: ChatResponse = serde_json::from_value(value)?;
    response.usage = usage;
    validate_output_breakpoints(&response)?;
    Ok(response)
}
pub fn encode_chat_response(response: &ChatResponse) -> Result<Value, CodecError> {
    validate_output_breakpoints(response)?;
    let mut plain = response.clone();
    let usage = plain.usage.take().as_ref().map(cache::encode).transpose()?;
    let mut value = serde_json::to_value(plain)?;
    for choice in value["choices"].as_array_mut().unwrap() {
        choice["message"] = ordered::encode_message(choice["message"].take())?;
    }
    let mut wire: chat::Response = serde_json::from_value(value)?;
    wire.usage = usage;
    Ok(serde_json::to_value(wire)?)
}
pub fn decode_embedding_response(value: Value) -> Result<EmbeddingResponse, CodecError> {
    let wire: embedding::Response = serde_json::from_value(value)?;
    if wire.object != "list" || wire.data.iter().any(|item| item.object != "embedding") {
        return Err(invalid("expected embedding list object"));
    }
    convert(wire)
}
pub fn encode_embedding_response(response: &EmbeddingResponse) -> Result<Value, CodecError> {
    let wire: embedding::Response = convert(response)?;
    Ok(serde_json::to_value(wire)?)
}
pub fn decode_chat_event(data: &str) -> Result<ChatEvent, CodecError> {
    if data.trim() == "[DONE]" {
        return Ok(ChatEvent::Done);
    }
    let mut wire: stream::Chunk = serde_json::from_str(data)?;
    if wire.object != "chat.completion.chunk" {
        return Err(invalid("expected chat.completion.chunk object"));
    }
    let usage = wire.usage.take().map(cache::decode).transpose()?;
    let mut value = serde_json::to_value(wire)?;
    for choice in value["choices"].as_array_mut().unwrap() {
        choice["delta"] = serde_json::to_value(ordered::decode_delta(choice["delta"].take())?)?;
    }
    let mut chunk: ChatChunk = serde_json::from_value(value)?;
    chunk.usage = usage;
    Ok(ChatEvent::Chunk(Box::new(chunk)))
}
pub fn encode_chat_event(event: &ChatEvent, public_model: &str) -> Result<String, CodecError> {
    match event {
        ChatEvent::Done => Ok("data: [DONE]\n\n".into()),
        ChatEvent::Chunk(chunk) => {
            let mut plain = (**chunk).clone();
            let usage = plain.usage.take().as_ref().map(cache::encode).transpose()?;
            let mut value = serde_json::to_value(&plain)?;
            for (choice, typed) in value["choices"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .zip(&plain.choices)
            {
                choice["delta"] = ordered::encode_delta(&typed.delta)?;
            }
            let mut wire: stream::Chunk = serde_json::from_value(value)?;
            wire.usage = usage;
            wire.model = public_model.into();
            Ok(format!("data: {}\n\n", serde_json::to_string(&wire)?))
        }
    }
}

// Only effort has an explicit correspondence between the two OpenAI APIs.
// Reject conflicting direct IR settings instead of silently choosing one.
fn reasoning_config(
    request: &ChatRequest,
) -> Result<Option<openlynx_protocol::openai::responses::ReasoningConfig>, CodecError> {
    let mut config = request.responses_reasoning.as_deref().cloned();
    if let Some(effort) = request.openai.reasoning_effort {
        let config = config.get_or_insert_with(Default::default);
        if config.effort.is_some_and(|e| e != effort) {
            return Err(invalid("conflicting OpenAI reasoning effort settings"));
        }
        config.effort = Some(effort);
    }
    Ok(config)
}
