//! Gemini Chat conversion. Unsupported native extensions fail rather than disappear.
mod ordered;
mod thinking;
use super::CodecError;
use crate::ir::*;
use openlynx_protocol::{gemini as w, openai::chat as o};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
fn bad(s: &str) -> CodecError {
    CodecError(s.into())
}
fn validate_function_response(result: &GeminiFunctionResponse) -> Result<(), CodecError> {
    use base64::Engine;
    let mut names = BTreeSet::new();
    for part in &result.parts {
        let blob = &part.inline_data;
        if !matches!(
            blob.mime_type.as_str(),
            "image/png" | "image/jpeg" | "image/webp"
        ) || blob.data.is_empty()
            || base64::engine::general_purpose::STANDARD
                .decode(&blob.data)
                .is_err()
        {
            return Err(bad("unsupported or invalid Gemini function response image"));
        }
        if let Some(name) = &blob.display_name
            && (name.is_empty() || !names.insert(name.as_str()))
        {
            return Err(bad(
                "function response display names must be nonempty and unique",
            ));
        }
    }
    let mut references = BTreeSet::new();
    let mut pending: Vec<_> = result.response.values().collect();
    // The response itself may also be a reference object.
    if result.response.len() == 1 && result.response.contains_key("$ref") {
        check_image_reference(&result.response["$ref"], &names, &mut references)?;
    }
    while let Some(value) = pending.pop() {
        match value {
            Value::Object(object) if object.len() == 1 && object.contains_key("$ref") => {
                check_image_reference(&object["$ref"], &names, &mut references)?;
            }
            Value::Object(object) => pending.extend(object.values()),
            Value::Array(array) => pending.extend(array.iter()),
            _ => {}
        }
    }
    Ok(())
}
fn check_image_reference<'a>(
    value: &'a Value,
    names: &BTreeSet<&str>,
    references: &mut BTreeSet<&'a str>,
) -> Result<(), CodecError> {
    let name = value
        .as_str()
        .ok_or_else(|| bad("image reference must be a display name"))?;
    if !names.contains(name) || !references.insert(name) {
        return Err(bad(
            "unmatched or repeated function response image reference",
        ));
    }
    Ok(())
}
fn message(role: Role) -> Message {
    Message {
        anthropic_cache_control: None,
        role,
        items: Vec::new(),
        tool_call_id: None,
        tool_error: false,
        name: None,
        refusal: None,
        audio: None,
    }
}
fn content_parts(content: Option<&Content>, images: bool) -> Result<Vec<w::Part>, CodecError> {
    match content {
        None => Ok(vec![]),
        Some(Content::Text(s)) => Ok(vec![w::Part {
            text: Some(s.clone()),
            ..Default::default()
        }]),
        Some(Content::Parts(parts)) => parts
            .iter()
            .map(|p| match p {
                ContentPart::GeminiText(p) => thinking::wire_text(p),
                ContentPart::Text {
                    anthropic_cache_control: None,
                    text,
                    prompt_cache_breakpoint: None,
                } => Ok(w::Part {
                    text: Some(text.clone()),
                    ..Default::default()
                }),
                ContentPart::ImageUrl {
                    anthropic_cache_control: None,
                    image_url,
                    prompt_cache_breakpoint: None,
                } if images => {
                    super::image::default_detail(image_url)?;
                    let super::image::Source::Base64 { mime, data } =
                        super::image::source(image_url)?
                    else {
                        return Err(bad("Gemini image conversion requires inline data"));
                    };
                    if mime == "image/gif" {
                        return Err(bad("GIF images unsupported by Gemini"));
                    }
                    Ok(w::Part {
                        inline_data: Some(w::Blob {
                            mime_type: mime.into(),
                            data: data.into(),
                        }),
                        ..Default::default()
                    })
                }
                _ => Err(bad("Gemini supports text content only in this increment")),
            })
            .collect(),
    }
}
fn check_part(p: &w::Part) -> Result<(), CodecError> {
    let payloads = usize::from(p.text.is_some())
        + usize::from(p.inline_data.is_some())
        + usize::from(p.function_call.is_some())
        + usize::from(p.function_response.is_some());
    if payloads > 1 || (payloads == 0 && p.thought_signature.as_deref().is_none_or(str::is_empty)) {
        return Err(bad(
            "part requires one supported payload or an opaque signature",
        ));
    }
    if thinking::annotated(p) && (p.inline_data.is_some() || p.function_response.is_some()) {
        return Err(bad("thinking metadata on this payload is unsupported"));
    }
    Ok(())
}
fn call(
    c: w::FunctionCall,
    id: String,
    gemini: Option<GeminiCall>,
) -> Result<ToolCall, CodecError> {
    if c.name.is_empty() || !c.args.is_object() || id.is_empty() {
        return Err(bad("invalid function call"));
    }
    Ok(ToolCall::Function {
        gemini,
        anthropic_cache_control: None,
        id,
        function: FunctionCall {
            name: c.name,
            arguments: serde_json::to_string(&c.args)?,
        },
    })
}
pub fn decode_chat(value: Value, model: &str, streaming: bool) -> Result<ChatRequest, CodecError> {
    let wire: w::Request = serde_json::from_value(value)?;
    if wire.contents.is_empty() || wire.contents.iter().any(|c| c.parts.is_empty()) {
        return Err(bad("contents and parts must be nonempty"));
    }
    let mut messages = vec![];
    let mut pending: Vec<(String, String)> = vec![];
    let mut seq = 0;
    // Reserve explicit identities across the history before assigning omitted IDs.
    let mut used_ids: BTreeSet<String> = wire
        .contents
        .iter()
        .flat_map(|c| &c.parts)
        .filter_map(|p| p.function_call.as_ref()?.id.clone())
        .collect();
    if let Some(s) = wire.system_instruction {
        let mut m = message(Role::System);
        let mut parts = vec![];
        for p in s.parts {
            check_part(&p)?;
            if thinking::annotated(&p) {
                return Err(bad("system instructions cannot carry thoughts"));
            }
            parts.push(ContentPart::Text {
                anthropic_cache_control: None,
                prompt_cache_breakpoint: None,
                text: p
                    .text
                    .ok_or_else(|| bad("system instruction must be text"))?,
            });
        }
        m.items.push(MessageItem::Content(Content::Parts(parts)));
        messages.push(m);
    }
    for c in wire.contents {
        let role = match c.role.as_deref().unwrap_or("user") {
            "user" => Role::User,
            "model" => Role::Assistant,
            _ => return Err(bad("unsupported content role")),
        };
        let mut m = message(role.clone());
        let mut parts = vec![];
        for p in c.parts {
            check_part(&p)?;
            if thinking::annotated(&p) && role != Role::Assistant {
                return Err(bad("thinking metadata requires model role"));
            }
            let metadata = thinking::call_metadata(&p);
            if p.text.is_some() || (p.function_call.is_none() && p.thought_signature.is_some()) {
                parts.push(thinking::text(p));
            } else if let Some(blob) = p.inline_data {
                if role != Role::User
                    || !matches!(
                        blob.mime_type.as_str(),
                        "image/png" | "image/jpeg" | "image/webp"
                    )
                {
                    return Err(bad("unsupported inline image type or role"));
                }
                parts.push(ContentPart::ImageUrl {
                    anthropic_cache_control: None,
                    prompt_cache_breakpoint: None,
                    image_url: ImageUrl {
                        url: format!("data:{};base64,{}", blob.mime_type, blob.data),
                        detail: None,
                    },
                });
            } else if let Some(c) = p.function_call {
                if role != Role::Assistant {
                    return Err(bad("function calls require model role"));
                }
                let id = c.id.clone().unwrap_or_else(|| {
                    loop {
                        let id = format!("gemini_call_{seq}");
                        seq += 1;
                        if used_ids.insert(id.clone()) {
                            break id;
                        }
                    }
                });
                if pending.iter().any(|(i, _)| i == &id) {
                    return Err(bad("duplicate tool call id"));
                }
                pending.push((id.clone(), c.name.clone()));
                if !parts.is_empty() {
                    m.items
                        .push(MessageItem::Content(Content::Parts(std::mem::take(
                            &mut parts,
                        ))));
                }
                m.items.push(MessageItem::ToolCall(call(c, id, metadata)?));
            } else if let Some(r) = p.function_response {
                if role != Role::User || !r.response.is_object() {
                    return Err(bad("invalid function response"));
                }
                let matches: Vec<_> = pending
                    .iter()
                    .enumerate()
                    .filter(|(_, (id, name))| {
                        name == &r.name && r.id.as_ref().is_none_or(|v| v == id)
                    })
                    .map(|(i, _)| i)
                    .collect();
                if matches.len() != 1 {
                    return Err(bad("unmatched or ambiguous function response"));
                }
                let (id, _) = pending.remove(matches[0]);
                let mut t = message(Role::Tool);
                t.tool_call_id = Some(id);
                let content = match r.parts {
                    Some(parts) => Content::Parts(vec![ContentPart::GeminiFunctionResponse(
                        GeminiFunctionResponse {
                            response: r.response.as_object().unwrap().clone(),
                            parts,
                        },
                    )]),
                    None => Content::Text(serde_json::to_string(&r.response)?),
                };
                t.items.push(MessageItem::Content(content));
                if !parts.is_empty() {
                    let mut text = message(Role::User);
                    text.items
                        .push(MessageItem::Content(Content::Parts(std::mem::take(
                            &mut parts,
                        ))));
                    messages.push(text);
                }
                messages.push(t);
            }
        }
        if !parts.is_empty() {
            m.items.push(MessageItem::Content(Content::Parts(parts)));
        }
        if !m.items.is_empty() {
            messages.push(m);
        }
    }
    let g = wire.generation_config.unwrap_or_default();
    let tools = wire
        .tools
        .map(|tools| {
            tools
                .into_iter()
                .flat_map(|t| t.function_declarations)
                .map(|f| {
                    if f.parameters.is_some() && f.parameters_json_schema.is_some() {
                        return Err(bad("conflicting function schemas"));
                    }
                    let parameters = match f.parameters {
                        Some(v) => Some(schema_to_json(v)?),
                        None => f.parameters_json_schema,
                    };
                    Ok(Tool::Function {
                        anthropic_cache_control: None,
                        function: o::FunctionDefinition {
                            name: f.name,
                            description: f.description,
                            parameters,
                            strict: None,
                        },
                    })
                })
                .collect::<Result<Vec<_>, CodecError>>()
        })
        .transpose()?;
    let tool_choice = wire
        .tool_config
        .map(|t| {
            let c = t.function_calling_config;
            match (c.mode.as_str(), c.allowed_function_names) {
                ("AUTO", None) => Ok(o::ToolChoice::Mode(o::ToolMode::Auto)),
                ("NONE", None) => Ok(o::ToolChoice::Mode(o::ToolMode::None)),
                ("ANY", None) => Ok(o::ToolChoice::Mode(o::ToolMode::Required)),
                ("ANY", Some(names)) if names.len() == 1 => {
                    Ok(o::ToolChoice::Named(o::NamedTool::Function {
                        function: o::FunctionName {
                            name: names[0].clone(),
                        },
                    }))
                }
                _ => Err(bad("unsupported function calling configuration")),
            }
        })
        .transpose()?;
    let r = ChatRequest {
        responses_reasoning: None,
        responses_include_encrypted: false,
        gemini_thinking: g.thinking_config.clone(),
        anthropic_thinking: None,
        anthropic_cache_control: None,
        model: model.into(),
        messages,
        stream: Some(streaming),
        generation: Generation {
            temperature: g.temperature,
            max_tokens: g.max_output_tokens,
            top_p: g.top_p,
            frequency_penalty: g.frequency_penalty,
            presence_penalty: g.presence_penalty,
            seed: g.seed,
            stop: g.stop_sequences.map(o::Stop::Multiple),
            n: g.candidate_count,
            ..Default::default()
        },
        openai: Box::new(OpenAiOptions {
            tools,
            tool_choice,
            ..Default::default()
        }),
    };
    super::openai::validate_portable_chat(&thinking::portable(&r)?)?;
    if r.generation.n.is_some_and(|n| n != 1) {
        return Err(bad("only one Gemini candidate is supported"));
    }
    Ok(r)
}
// Convert only schema positions. Defaults are literal data, not nested schemas.
fn schema_to_json(mut v: Value) -> Result<Value, CodecError> {
    let obj = v
        .as_object_mut()
        .ok_or_else(|| bad("function schema must be an object"))?;
    let nullable = match obj.remove("nullable") {
        None | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        _ => return Err(bad("invalid nullable")),
    };
    // Gemini documents nullable independently of enum/anyOf. Do not guess
    // whether it overrides their constraints when converting to JSON Schema.
    if nullable && (obj.contains_key("enum") || obj.contains_key("anyOf")) {
        return Err(bad(
            "nullable with enum or anyOf requires parametersJsonSchema",
        ));
    }
    for (key, value) in obj.iter_mut() {
        match key.as_str() {
            "type" => {
                let kind = value
                    .as_str()
                    .ok_or_else(|| bad("invalid schema type"))?
                    .to_ascii_lowercase();
                if ![
                    "string", "number", "integer", "boolean", "array", "object", "null",
                ]
                .contains(&kind.as_str())
                {
                    return Err(bad("unsupported schema type"));
                }
                *value = Value::String(kind);
            }
            "properties" => {
                let properties = value
                    .as_object_mut()
                    .ok_or_else(|| bad("schema properties must be an object"))?;
                for property in properties.values_mut() {
                    *property = schema_to_json(property.take())?;
                }
            }
            "items" => *value = schema_to_json(value.take())?,
            "anyOf" => {
                let alternatives = value
                    .as_array_mut()
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| bad("schema anyOf must be a nonempty array"))?;
                for alternative in alternatives {
                    *alternative = schema_to_json(alternative.take())?;
                }
            }
            "minItems" | "maxItems" | "minProperties" | "maxProperties" | "minLength"
            | "maxLength" => {
                // Proto JSON encodes int64 as strings; JSON Schema requires numbers.
                // Accept ordinary nonnegative integers too, without rounding floats.
                let count = match value {
                    Value::String(s) if !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) => {
                        s.parse::<i64>().ok()
                    }
                    _ => value.as_i64(),
                }
                .filter(|n| *n >= 0)
                .ok_or_else(|| bad("schema count must be a nonnegative int64"))?;
                *value = Value::from(count);
            }
            "required" | "enum" => {
                if value
                    .as_array()
                    .is_none_or(|values| values.iter().any(|v| !v.is_string()))
                {
                    return Err(bad("schema required and enum must contain strings"));
                }
            }
            "title" | "description" | "format" | "pattern" => {
                if !value.is_string() {
                    return Err(bad("schema annotation must be a string"));
                }
            }
            "minimum" | "maximum" => {
                if !value.is_number() {
                    return Err(bad("schema bound must be a number"));
                }
            }
            "default" => {}
            _ => {
                return Err(bad(
                    "unsupported Gemini Schema field; use parametersJsonSchema",
                ));
            }
        }
    }
    if obj.contains_key("enum") && obj.get("type").and_then(Value::as_str) != Some("string") {
        return Err(bad("Gemini Schema enum supports strings only"));
    }
    if nullable {
        let kind = obj
            .remove("type")
            .ok_or_else(|| bad("nullable schema requires type"))?;
        obj.insert(
            "type".into(),
            if kind == "null" {
                kind
            } else {
                serde_json::json!([kind, "null"])
            },
        );
    }
    Ok(v)
}
pub fn encode_chat(r: &ChatRequest) -> Result<Value, CodecError> {
    if r.responses_reasoning.is_some() || r.responses_include_encrypted {
        return Err(bad("Gemini cannot represent Responses reasoning controls"));
    }
    super::openai::validate_portable_chat(&thinking::portable(r)?)?;
    let mut options = (*r.openai).clone();
    options.tools = None;
    options.tool_choice = None;
    options.stream_options = None;
    if options != OpenAiOptions::default()
        || r.openai
            .stream_options
            .as_ref()
            .is_some_and(|s| s.include_obfuscation.is_some())
    {
        return Err(bad("unsupported OpenAI options for Gemini"));
    }
    let g = &r.generation;
    if g.logit_bias.is_some() || g.max_completion_tokens.is_some() || g.n.is_some_and(|n| n != 1) {
        return Err(bad("unsupported generation options for Gemini"));
    }
    let mut wire = w::Request::default();
    let mut pending = BTreeMap::new();
    let mut results = vec![];
    let mut after_results = false;
    for m in &r.messages {
        if m.role != Role::Tool && !pending.is_empty() {
            return Err(bad(
                "tool results must immediately follow all calls in a batch",
            ));
        }
        if m.refusal.is_some()
            || m.audio.is_some()
            || m.name.is_some()
            || (m.role != Role::Tool && m.tool_call_id.is_some())
        {
            return Err(bad("unsupported message metadata"));
        }
        if m.role == Role::Tool {
            super::validate_message_items(&m.items)?;
            let (response, image_parts) = match m.content() {
                Some(Content::Parts(parts))
                    if matches!(parts.as_slice(), [ContentPart::GeminiFunctionResponse(_)]) =>
                {
                    let ContentPart::GeminiFunctionResponse(result) = &parts[0] else {
                        unreachable!()
                    };
                    (
                        Value::Object(result.response.clone()),
                        Some(result.parts.clone()),
                    )
                }
                content => {
                    let parts = content_parts(content, false)?;
                    if parts.len() > 1 {
                        return Err(bad(
                            "multiple tool result text parts cannot be represented in Gemini",
                        ));
                    }
                    let text = parts.first().and_then(|p| p.text.as_deref()).unwrap_or("");
                    let response = match serde_json::from_str::<Value>(text) {
                        Ok(v) if v.is_object() => v,
                        _ => serde_json::json!({"result":text}),
                    };
                    (response, None)
                }
            };
            let id = m
                .tool_call_id
                .as_ref()
                .ok_or_else(|| bad("missing tool id"))?;
            let (name, wire_id) = pending
                .remove(id)
                .ok_or_else(|| bad("unknown tool response id"))?;
            results.push(w::Part {
                function_response: Some(w::FunctionResponse {
                    id: wire_id,
                    name,
                    response,
                    parts: image_parts,
                }),
                ..Default::default()
            });
            if pending.is_empty() {
                wire.contents.push(w::Content {
                    role: Some("user".into()),
                    parts: std::mem::take(&mut results),
                });
                after_results = true;
            }
            continue;
        }
        let mut parts = vec![];
        for item in &m.items {
            if let Some(content) = item.as_content() {
                parts.extend(content_parts(Some(content), m.role == Role::User)?);
            } else if let Some(ToolCall::Function {
                id,
                function,
                gemini,
                ..
            }) = item.as_tool_call()
            {
                let part = thinking::wire_call(id, function, gemini.as_ref())?;
                let wire_id = part.function_call.as_ref().unwrap().id.clone();
                if pending
                    .insert(id.clone(), (function.name.clone(), wire_id))
                    .is_some()
                {
                    return Err(bad("duplicate function call"));
                }
                parts.push(part);
            }
        }
        match m.role {
            Role::System => {
                if !wire.contents.is_empty() {
                    return Err(bad("system instruction must precede conversation"));
                }
                wire.system_instruction
                    .get_or_insert_with(Default::default)
                    .parts
                    .extend(parts);
            }
            Role::Developer => return Err(bad("developer role is not representable in Gemini")),
            _ => {
                if m.role == Role::User && after_results {
                    wire.contents.last_mut().unwrap().parts.extend(parts);
                } else {
                    wire.contents.push(w::Content {
                        role: Some(
                            if m.role == Role::Assistant {
                                "model"
                            } else {
                                "user"
                            }
                            .into(),
                        ),
                        parts,
                    });
                }
                after_results = false;
            }
        }
    }
    if !pending.is_empty() {
        return Err(bad("missing tool results"));
    }
    if wire.contents.is_empty() {
        return Err(bad("conversation must be nonempty"));
    }
    wire.generation_config = Some(w::GenerationConfig {
        thinking_config: r.gemini_thinking.clone(),
        temperature: g.temperature,
        max_output_tokens: g.max_tokens,
        top_p: g.top_p,
        frequency_penalty: g.frequency_penalty,
        presence_penalty: g.presence_penalty,
        seed: g.seed,
        candidate_count: g.n,
        stop_sequences: g.stop.as_ref().map(|s| match s {
            o::Stop::Single(s) => vec![s.clone()],
            o::Stop::Multiple(v) => v.clone(),
        }),
    });
    wire.tools = r
        .openai
        .tools
        .as_ref()
        .map(|ts| {
            ts.iter()
                .map(|Tool::Function { function: f, .. }| {
                    if f.strict == Some(true) {
                        return Err(bad("strict tools unsupported"));
                    }
                    Ok(w::FunctionDeclaration {
                        name: f.name.clone(),
                        description: f.description.clone(),
                        parameters: None,
                        parameters_json_schema: f.parameters.clone(),
                    })
                })
                .collect::<Result<Vec<_>, CodecError>>()
                .map(|function_declarations| {
                    vec![w::Tool {
                        function_declarations,
                    }]
                })
        })
        .transpose()?;
    wire.tool_config = r.openai.tool_choice.as_ref().map(|c| {
        let (mode, names) = match c {
            o::ToolChoice::Mode(m) => (
                match m {
                    o::ToolMode::Auto => "AUTO",
                    o::ToolMode::None => "NONE",
                    o::ToolMode::Required => "ANY",
                },
                None,
            ),
            o::ToolChoice::Named(o::NamedTool::Function { function, .. }) => {
                ("ANY", Some(vec![function.name.clone()]))
            }
        };
        w::ToolConfig {
            function_calling_config: w::FunctionCallingConfig {
                mode: mode.into(),
                allowed_function_names: names,
            },
        }
    });
    Ok(serde_json::to_value(wire)?)
}
fn stop(s: &str, tools: bool) -> Result<String, CodecError> {
    Ok(match s {
        "STOP" => {
            if tools {
                "tool_calls"
            } else {
                "stop"
            }
        }
        "MAX_TOKENS" => "length",
        "SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII" => "content_filter",
        _ => return Err(bad("unsupported or failed Gemini finish reason")),
    }
    .into())
}
fn native_stop(s: &str) -> Result<String, CodecError> {
    Ok(match s {
        "stop" | "tool_calls" => "STOP",
        "length" => "MAX_TOKENS",
        "content_filter" => "SAFETY",
        _ => return Err(bad("unsupported finish reason")),
    }
    .into())
}
fn usage(usage: Option<w::Usage>) -> Result<Option<Usage>, CodecError> {
    let Some(u) = usage else { return Ok(None) };
    // Cache and thought details alone cannot establish the request's token counts.
    if u.prompt_token_count.is_none()
        && u.candidates_token_count.is_none()
        && u.total_token_count.is_none()
    {
        return Ok(None);
    }
    let prompt_tokens = u.prompt_token_count.unwrap_or(0);
    // Gemini candidates exclude thoughts; the IR completion count includes them.
    let completion_tokens = u
        .candidates_token_count
        .unwrap_or(0)
        .checked_add(u.thoughts_token_count.unwrap_or(0))
        .ok_or_else(|| bad("token count overflow"))?;
    let total_tokens = prompt_tokens
        .checked_add(completion_tokens)
        .ok_or_else(|| bad("token count overflow"))?;
    if u.total_token_count.is_some_and(|n| n != total_tokens)
        || u.cached_content_token_count
            .is_some_and(|n| n > prompt_tokens)
    {
        return Err(bad("inconsistent token counts"));
    }
    Ok(Some(Usage {
        prompt_tokens,
        completion_tokens,
        total_tokens,
        cache_creation: None,
        prompt_tokens_details: u.cached_content_token_count.map(|n| PromptTokensDetails {
            cached_tokens: Some(n),
            audio_tokens: None,
        }),
        completion_tokens_details: u.thoughts_token_count.map(|n| CompletionTokensDetails {
            reasoning_tokens: Some(n),
            audio_tokens: None,
            accepted_prediction_tokens: None,
            rejected_prediction_tokens: None,
        }),
    }))
}
fn native_usage(u: &Usage) -> Result<w::Usage, CodecError> {
    if u.cache_creation.is_some() {
        return Err(bad("Gemini cannot represent cache creation usage"));
    }
    if u.prompt_tokens_details
        .as_ref()
        .is_some_and(|d| d.audio_tokens.is_some())
        || u.completion_tokens_details.as_ref().is_some_and(|d| {
            d.audio_tokens.is_some()
                || d.accepted_prediction_tokens.is_some()
                || d.rejected_prediction_tokens.is_some()
        })
    {
        return Err(bad("unsupported token usage details"));
    }
    let reasoning = u
        .completion_tokens_details
        .as_ref()
        .and_then(|d| d.reasoning_tokens)
        .unwrap_or(0);
    let candidates = u
        .completion_tokens
        .checked_sub(reasoning)
        .ok_or_else(|| bad("reasoning tokens exceed completion count"))?;
    if u.prompt_tokens.checked_add(u.completion_tokens) != Some(u.total_tokens)
        || u.prompt_tokens_details
            .as_ref()
            .and_then(|d| d.cached_tokens)
            .is_some_and(|n| n > u.prompt_tokens)
    {
        return Err(bad("inconsistent token counts"));
    }
    Ok(w::Usage {
        prompt_token_count: Some(u.prompt_tokens),
        candidates_token_count: Some(candidates),
        total_token_count: Some(u.total_tokens),
        cached_content_token_count: u
            .prompt_tokens_details
            .as_ref()
            .and_then(|d| d.cached_tokens),
        thoughts_token_count: u
            .completion_tokens_details
            .as_ref()
            .and_then(|d| d.reasoning_tokens),
    })
}
fn flush_response_parts(items: &mut Vec<MessageItem>, parts: &mut Vec<ContentPart>) {
    if parts.is_empty() {
        return;
    }
    let parts = std::mem::take(parts);
    if parts
        .iter()
        .any(|part| matches!(part, ContentPart::GeminiText(_)))
    {
        items.push(MessageItem::Content(Content::Parts(parts)));
    } else {
        let text: String = parts
            .into_iter()
            .filter_map(|part| match part {
                ContentPart::Text { text, .. } => Some(text),
                _ => None,
            })
            .collect();
        if !text.is_empty() {
            items.push(MessageItem::Content(Content::Text(text)));
        }
    }
}
pub fn decode_chat_response(v: Value) -> Result<ChatResponse, CodecError> {
    let w: w::Response = serde_json::from_value(v)?;
    let cs = w.candidates.ok_or_else(|| bad("missing candidates"))?;
    if cs.len() != 1 {
        return Err(bad("expected one candidate"));
    }
    let mut choices = vec![];
    for c in cs {
        let mut parts = vec![];
        let mut items = vec![];
        let mut tools = 0;
        if let Some(content) = c.content {
            if content.role.as_deref().is_some_and(|r| r != "model") {
                return Err(bad("invalid response role"));
            }
            for p in content.parts {
                check_part(&p)?;
                let metadata = thinking::call_metadata(&p);
                if p.text.is_some() || (p.function_call.is_none() && p.thought_signature.is_some())
                {
                    parts.push(thinking::text(p));
                } else if let Some(c) = p.function_call {
                    let id =
                        c.id.clone()
                            .unwrap_or_else(|| format!("gemini_call_{tools}"));
                    flush_response_parts(&mut items, &mut parts);
                    items.push(MessageItem::ToolCall(call(c, id, metadata)?));
                    tools += 1;
                } else {
                    return Err(bad("unsupported model output part"));
                }
            }
        }
        flush_response_parts(&mut items, &mut parts);
        let finish = stop(
            c.finish_reason
                .as_deref()
                .ok_or_else(|| bad("missing finish reason"))?,
            tools != 0,
        )?;
        choices.push(Choice {
            index: c.index.unwrap_or(0),
            message: ResponseMessage {
                role: Role::Assistant,
                items,
                refusal: None,
                audio: None,
            },
            finish_reason: Some(finish),
            logprobs: None,
        });
    }
    Ok(ChatResponse {
        id: w.response_id.unwrap_or_default(),
        object: "chat.completion".into(),
        created: 0,
        model: w.model_version.unwrap_or_default(),
        choices,
        usage: usage(w.usage_metadata)?,
        system_fingerprint: None,
        service_tier: None,
    })
}
pub fn encode_chat_response(r: &ChatResponse) -> Result<Value, CodecError> {
    super::openai::validate_output_breakpoints(r)?;
    if r.choices.len() != 1 || r.service_tier.is_some() || r.system_fingerprint.is_some() {
        return Err(bad("unsupported response metadata or choices"));
    }
    let mut candidates = vec![];
    for c in &r.choices {
        if c.message.role != Role::Assistant
            || c.message.refusal.is_some()
            || c.message.audio.is_some()
            || c.logprobs.is_some()
        {
            return Err(bad("unsupported response payload"));
        }
        let mut parts = vec![];
        for item in &c.message.items {
            if let Some(content) = item.as_content() {
                parts.extend(content_parts(Some(content), false)?);
            } else if let Some(ToolCall::Function {
                id,
                function,
                gemini,
                ..
            }) = item.as_tool_call()
            {
                parts.push(thinking::wire_call(id, function, gemini.as_ref())?);
            }
        }
        candidates.push(w::Candidate {
            content: Some(w::Content {
                role: Some("model".into()),
                parts,
            }),
            finish_reason: Some(native_stop(
                c.finish_reason
                    .as_deref()
                    .ok_or_else(|| bad("missing finish reason"))?,
            )?),
            index: Some(c.index),
        });
    }
    Ok(serde_json::to_value(w::Response {
        candidates: Some(candidates),
        usage_metadata: r.usage.as_ref().map(native_usage).transpose()?,
        model_version: Some(r.model.clone()),
        response_id: Some(r.id.clone()),
    })?)
}
const DEFAULT_LIMIT: usize = 1024 * 1024;
pub struct StreamDecoder {
    terminal: bool,
    failed: bool,
    done: bool,
    tools: u32,
    parts: u32,
    max_bytes: usize,
}
impl Default for StreamDecoder {
    fn default() -> Self {
        Self::new()
    }
}
impl StreamDecoder {
    pub fn new() -> Self {
        Self::with_limit(DEFAULT_LIMIT)
    }
    pub fn with_limit(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            terminal: false,
            failed: false,
            done: false,
            tools: 0,
            parts: 0,
        }
    }
    pub fn push(
        &mut self,
        event: &openlynx_protocol::framing::Event,
    ) -> Result<Vec<ChatEvent>, CodecError> {
        let result = self.push_inner(event);
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    fn push_inner(
        &mut self,
        event: &openlynx_protocol::framing::Event,
    ) -> Result<Vec<ChatEvent>, CodecError> {
        if self.failed
            || self.done
            || event.data.len() > self.max_bytes
            || event.event.as_deref().is_some_and(|e| e != "message")
        {
            return Err(bad("invalid Gemini stream event"));
        }
        let w: w::Response = serde_json::from_str(&event.data)?;
        let mut chunk = ChatChunk {
            id: w.response_id.unwrap_or_default(),
            object: "chat.completion.chunk".into(),
            created: 0,
            model: w.model_version.unwrap_or_default(),
            choices: vec![],
            usage: None,
            system_fingerprint: None,
            service_tier: None,
            obfuscation: None,
        };
        let candidates = w.candidates.unwrap_or_default();
        if candidates.len() > 1 {
            return Err(bad("unexpected stream candidates"));
        }
        let mut deltas = vec![];
        if let Some(c) = candidates.into_iter().next() {
            if self.terminal || c.index.unwrap_or(0) != 0 {
                return Err(bad("unexpected stream candidate"));
            }
            if let Some(content) = c.content {
                if content.role.as_deref().is_some_and(|r| r != "model") {
                    return Err(bad("invalid response role"));
                }
                for p in content.parts {
                    check_part(&p)?;
                    let metadata = thinking::call_metadata(&p);
                    let mut delta = Delta {
                        role: Some(Role::Assistant),
                        ..Default::default()
                    };
                    let payload = if p.text.is_some()
                        || (p.function_call.is_none() && p.thought_signature.is_some())
                    {
                        match thinking::text(p) {
                            ContentPart::GeminiText(p) => PartDelta::GeminiText(p),
                            ContentPart::Text { text, .. } => PartDelta::Text(text),
                            _ => unreachable!(),
                        }
                    } else if let Some(c) = p.function_call {
                        let id =
                            c.id.clone()
                                .unwrap_or_else(|| format!("gemini_call_{}", self.tools));
                        let ToolCall::Function {
                            id,
                            function,
                            gemini,
                            ..
                        } = call(c, id, metadata)?;
                        let payload = PartDelta::ToolCall(ToolCallDelta {
                            gemini,
                            index: self.tools,
                            id: Some(id),
                            r#type: Some(FunctionType::Function),
                            function: Some(FunctionDelta {
                                name: Some(function.name),
                                arguments: Some(function.arguments),
                            }),
                        });
                        self.tools = self
                            .tools
                            .checked_add(1)
                            .ok_or_else(|| bad("too many tool calls"))?;
                        payload
                    } else {
                        return Err(bad("unsupported model output part"));
                    };
                    let position = StreamPosition {
                        item: StreamItem::Ordered(self.parts),
                        part: 0,
                    };
                    let kind = if matches!(payload, PartDelta::ToolCall(_)) {
                        StreamPartKind::ToolCall
                    } else {
                        StreamPartKind::Text
                    };
                    delta.events = vec![
                        PositionedDelta {
                            position,
                            delta: PartDelta::Start(kind),
                        },
                        PositionedDelta {
                            position,
                            delta: payload,
                        },
                        PositionedDelta {
                            position,
                            delta: PartDelta::End,
                        },
                    ];
                    self.parts = self
                        .parts
                        .checked_add(1)
                        .ok_or_else(|| bad("too many stream parts"))?;
                    deltas.push(delta);
                }
            }
            let finish = c
                .finish_reason
                .as_deref()
                .map(|s| stop(s, self.tools > 0))
                .transpose()?;
            if finish.is_some() {
                self.terminal = true;
            }
            chunk.choices.push(StreamChoice {
                index: 0,
                delta: Delta::default(),
                finish_reason: finish,
                logprobs: None,
            });
        }
        let has_metadata = w.usage_metadata.is_some();
        let usage = usage(w.usage_metadata)?;
        if chunk.choices.is_empty() && usage.is_none() {
            return if has_metadata {
                Ok(Vec::new())
            } else {
                Err(bad("empty Gemini stream event"))
            };
        }
        // Splitting must not multiply a large identity by an unbounded part count.
        let per_part = std::mem::size_of::<ChatChunk>()
            + std::mem::size_of::<StreamChoice>()
            + 3 * std::mem::size_of::<PositionedDelta>()
            + chunk.id.len()
            + chunk.model.len()
            + chunk.object.len();
        if deltas.len().saturating_mul(per_part) > self.max_bytes {
            return Err(bad("Gemini stream part expansion exceeds limit"));
        }
        let mut out = vec![];
        // Observe the received frame usage before any part can fail downstream encoding.
        // Finish remains on the last part so no output is emitted after the terminal marker.
        if deltas.is_empty() {
            chunk.usage = usage;
            out.push(ChatEvent::Chunk(Box::new(chunk)));
        } else {
            let last = deltas.len() - 1;
            for (i, delta) in deltas.into_iter().enumerate() {
                let mut part = chunk.clone();
                part.choices[0].delta = delta;
                if i == 0 {
                    part.usage = usage.clone();
                }
                if i != last {
                    part.choices[0].finish_reason = None;
                }
                out.push(ChatEvent::Chunk(Box::new(part)));
            }
        }
        Ok(out)
    }
    pub fn finish(&mut self) -> Result<Vec<ChatEvent>, CodecError> {
        if self.failed || !self.terminal || self.done {
            self.failed = true;
            return Err(bad("Gemini stream ended without terminal finish reason"));
        }
        self.done = true;
        Ok(vec![ChatEvent::Done])
    }
}
#[derive(Default)]
struct PendingCall {
    position: Option<StreamPosition>,
    gemini: Option<GeminiCall>,
    id: String,
    name: String,
    args: String,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum PositionOwner {
    Text,
    GeminiText,
}
pub struct StreamEncoder {
    ordered: ordered::Encoder,
    pending_finish: Option<String>,
    model: String,
    calls: BTreeMap<u32, PendingCall>,
    text_position: Option<(StreamPosition, PositionOwner)>,
    bytes: usize,
    max_bytes: usize,
    terminal: bool,
    done: bool,
    failed: bool,
}
impl StreamEncoder {
    pub fn new(public_model: String) -> Self {
        Self::with_limit(public_model, DEFAULT_LIMIT)
    }
    pub fn with_limit(public_model: String, max_bytes: usize) -> Self {
        Self {
            ordered: ordered::Encoder::new(max_bytes),
            model: public_model,
            pending_finish: None,
            calls: BTreeMap::new(),
            text_position: None,
            bytes: 0,
            max_bytes,
            terminal: false,
            done: false,
            failed: false,
        }
    }
    pub fn push(&mut self, event: &ChatEvent) -> Result<String, CodecError> {
        let result = self.push_inner(event);
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    fn push_inner(&mut self, event: &ChatEvent) -> Result<String, CodecError> {
        if self.failed || self.done {
            return Err(bad("Gemini encoder already ended"));
        }
        let ChatEvent::Chunk(c) = event else {
            self.ordered.finish()?;
            if !self.terminal || !self.calls.is_empty() {
                return Err(bad("stream ended without completed candidate"));
            }
            self.done = true;
            let response = w::Response {
                candidates: Some(vec![w::Candidate {
                    finish_reason: self.pending_finish.take(),
                    index: Some(0),
                    content: None,
                }]),
                model_version: Some(self.model.clone()),
                ..Default::default()
            };
            return Ok(format!("data: {}\n\n", serde_json::to_string(&response)?));
        };
        if c.choices.len() > 1
            || c.service_tier.is_some()
            || c.system_fingerprint.is_some()
            || c.obfuscation.is_some()
        {
            return Err(bad("unsupported stream metadata or choices"));
        }
        let mut candidates = vec![];
        for choice in &c.choices {
            if self.terminal
                || choice.index != 0
                || choice.logprobs.is_some()
                || choice
                    .delta
                    .role
                    .as_ref()
                    .is_some_and(|r| *r != Role::Assistant)
            {
                return Err(bad("invalid stream choice"));
            }
            if choice.delta.events.len() > 1 {
                // Bound the new batch before cloning parts or serializing wire JSON.
                // A single event retains the existing per-payload/frame limits.
                let bytes = choice.delta.events.iter().fold(
                    choice
                        .delta
                        .events
                        .len()
                        .saturating_mul(std::mem::size_of::<PositionedDelta>()),
                    |bytes, event| {
                        bytes.saturating_add(match &event.delta {
                            PartDelta::Text(text) => text.len(),
                            PartDelta::GeminiText(text) => {
                                text.text.as_ref().map_or(0, String::len).saturating_add(
                                    text.thought_signature.as_ref().map_or(0, String::len),
                                )
                            }
                            _ => 0,
                        })
                    },
                );
                if bytes > self.max_bytes {
                    return Err(bad("Gemini event batch exceeds limit"));
                }
            }
            let mut parts = vec![];
            for event in &choice.delta.events {
                super::validate_position(event)?;
                if self.ordered.push(event, &mut parts)? {
                    continue;
                }
                let owner = match &event.delta {
                    PartDelta::Text(_) => Some(PositionOwner::Text),
                    PartDelta::GeminiText(_) => Some(PositionOwner::GeminiText),
                    PartDelta::ToolCall(_) => None,
                    _ => return Err(bad("invalid stream choice")),
                };
                if let Some(owner) = owner {
                    if let Some((previous, previous_owner)) = self.text_position {
                        let compatible = match (previous.item, event.position.item) {
                            (StreamItem::Ordered(_), StreamItem::Ordered(_)) => {
                                event.position >= previous
                            }
                            (StreamItem::OpenAiMessage, StreamItem::OpenAiMessage) => {
                                event.position == previous
                            }
                            _ => false,
                        };
                        if !compatible
                            || (previous.item == event.position.item && previous_owner != owner)
                        {
                            return Err(bad("text stream position regressed or changed ownership"));
                        }
                    }
                    self.text_position = Some((event.position, owner));
                }
                match &event.delta {
                    PartDelta::GeminiText(part) => {
                        if choice.delta.events.len() != 1 || !self.calls.is_empty() {
                            return Err(bad(
                                "Gemini text/signature part must precede tool calls and remain separate",
                            ));
                        }
                        parts.push(thinking::wire_text(part)?);
                    }
                    PartDelta::Text(text) => {
                        if !self.calls.is_empty() {
                            return Err(bad("text after streamed tool calls is unsupported"));
                        }
                        parts.push(w::Part {
                            text: Some(text.clone()),
                            ..Default::default()
                        });
                    }
                    PartDelta::ToolCall(d) => {
                        if self.text_position.is_some_and(|(text, _)| matches!(
                            (text.item, event.position.item),
                            (StreamItem::Ordered(text), StreamItem::Ordered(tool)) if tool <= text
                        )) || self.calls.iter().any(|(index, call)| {
                            *index != d.index && call.position == Some(event.position)
                        }) {
                            return Err(bad("tool stream position already belongs to another item"));
                        }
                        let added = if self.calls.contains_key(&d.index) {
                            0
                        } else {
                            std::mem::size_of::<PendingCall>() + std::mem::size_of::<u32>()
                        };
                        let added = added
                            + d.gemini
                                .as_ref()
                                .and_then(|m| m.thought_signature.as_ref())
                                .map_or(0, String::len)
                            + d.id.as_ref().map_or(0, String::len)
                            + d.function.as_ref().map_or(0, |f| {
                                f.name.as_ref().map_or(0, String::len)
                                    + f.arguments.as_ref().map_or(0, String::len)
                            });
                        self.bytes = self
                            .bytes
                            .checked_add(added)
                            .ok_or_else(|| bad("tool state limit"))?;
                        if self.bytes > self.max_bytes
                            || self.calls.len() >= self.max_bytes
                                && !self.calls.contains_key(&d.index)
                        {
                            return Err(bad("tool arguments exceed limit"));
                        }
                        let call = self.calls.entry(d.index).or_default();
                        if call
                            .position
                            .as_ref()
                            .is_some_and(|position| position != &event.position)
                        {
                            return Err(bad("tool call changed stream position"));
                        }
                        call.position = Some(event.position);
                        if let Some(meta) = &d.gemini {
                            if call.gemini.is_some() {
                                return Err(bad("duplicate Gemini call metadata"));
                            }
                            call.gemini = Some(meta.clone());
                        }
                        if let Some(id) = &d.id {
                            if !call.id.is_empty() {
                                return Err(bad("duplicate tool id"));
                            }
                            call.id = id.clone();
                        }
                        if let Some(f) = &d.function {
                            if let Some(name) = &f.name {
                                if !call.name.is_empty() {
                                    return Err(bad("duplicate tool name"));
                                }
                                call.name = name.clone();
                            }
                            if let Some(args) = &f.arguments {
                                call.args.push_str(args);
                            }
                        }
                    }
                    _ => return Err(bad("invalid stream choice")),
                }
            }
            let finish = choice
                .finish_reason
                .as_deref()
                .map(native_stop)
                .transpose()?;
            if finish.is_some() {
                self.ordered.finish()?;
                for (_, call) in std::mem::take(&mut self.calls) {
                    parts.push(thinking::wire_call(
                        &call.id,
                        &FunctionCall {
                            name: call.name,
                            arguments: call.args,
                        },
                        call.gemini.as_ref(),
                    )?);
                }
                self.bytes = 0;
                self.terminal = true;
                self.pending_finish = finish.clone();
            }
            if !parts.is_empty() {
                candidates.push(w::Candidate {
                    content: (!parts.is_empty()).then_some(w::Content {
                        role: Some("model".into()),
                        parts,
                    }),
                    finish_reason: None,
                    index: Some(0),
                });
            }
        }
        let usage_metadata = c.usage.as_ref().map(native_usage).transpose()?;
        if candidates.is_empty() && usage_metadata.is_none() {
            return Ok(String::new());
        }
        let response = w::Response {
            candidates: (!candidates.is_empty()).then_some(candidates),
            usage_metadata,
            model_version: Some(self.model.clone()),
            response_id: Some(c.id.clone()),
        };
        let data = serde_json::to_string(&response)?;
        if data.len() > self.max_bytes {
            return Err(bad("Gemini stream frame exceeds limit"));
        }
        Ok(format!("data: {data}\n\n"))
    }
}
