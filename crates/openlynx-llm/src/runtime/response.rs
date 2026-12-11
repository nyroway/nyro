//! Response conversion owns an accepted upstream; it never dispatches another attempt.
use super::{Failure, Runtime, endpoint::Endpoint, json_response, stream::StreamState};
use crate::{
    Workload,
    codec::{ChatFormat, anthropic, gemini, openai},
    health::Attempt,
    observation::AttemptObservation,
    provider::Driver,
};
use axum::{
    body::Body,
    http::{Response as HttpResponse, StatusCode},
};
use futures::StreamExt;
use serde_json::Value;

impl Runtime {
    pub(super) async fn decode_response(
        &self,
        response: reqwest::Response,
        provider: &Driver,
        endpoint: &Endpoint,
        request: &super::Input,
        health: &mut Option<Attempt>,
        attempt: &mut Option<AttemptObservation>,
    ) -> Result<HttpResponse<Body>, Failure> {
        let streaming = request.is_streaming();
        let public_model = request.model().to_owned();
        let options = self
            .policies
            .execution
            .get(&public_model)
            .unwrap_or(&self.options);
        let workload = endpoint.workload;
        let include_usage = request.include_usage();
        let native = endpoint.api.chat_format().is_some_and(|fmt| {
            provider.api == endpoint.api && request.native_for(fmt) && provider.native_chat
        });
        if streaming {
            let upstream_format = provider.api.chat_format().expect("chat stream");
            let downstream_format = endpoint.api.chat_format().expect("chat stream");
            let is_sse = response
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| {
                    v.split(';')
                        .next()
                        .is_some_and(|v| v.trim().eq_ignore_ascii_case("text/event-stream"))
                });
            if !is_sse {
                return Err(Failure::upstream());
            }
            let mut state = StreamState::new(
                response,
                upstream_format,
                downstream_format,
                public_model.clone(),
                options.max_frame_bytes,
                include_usage,
                attempt.take(),
            );
            if native {
                state = state.with_native(super::native::Stream::new(
                    downstream_format,
                    public_model,
                    include_usage,
                )?);
            }
            // Validate one complete frame before handing the response to HTTP. This is not a flush acknowledgement.
            let first = state.next_frame().await?.ok_or_else(Failure::upstream)?;
            let health = health.take();
            let output = futures::stream::once(async { Ok::<_, Failure>(first) }).chain(
                futures::stream::try_unfold((state, health), |(mut state, health)| async move {
                    match state.next_frame().await {
                        Ok(Some(frame)) => Ok(Some((frame, (state, health)))),
                        Ok(None) => {
                            if let Some(health) = health {
                                health.success();
                            }
                            Ok(None)
                        }
                        Err(error) => {
                            if let Some(health) = health {
                                health.failure();
                            }
                            Err(error)
                        }
                    }
                }),
            );
            return Ok(HttpResponse::builder()
                .header("content-type", "text/event-stream")
                .header("cache-control", "no-cache")
                .body(Body::from_stream(output))
                .expect("static response headers"));
        }
        let mut input = response.bytes_stream();
        let mut bytes = Vec::new();
        while let Some(chunk) = input.next().await {
            let chunk = chunk.map_err(|_| {
                if let Some(attempt) = attempt.as_mut() {
                    attempt.fail("transport_error");
                }
                Failure::upstream()
            })?;
            if chunk.len() > options.max_response_bytes.saturating_sub(bytes.len()) {
                return Err(Failure::upstream());
            }
            bytes.extend_from_slice(&chunk);
        }
        let payload: Value = serde_json::from_slice(&bytes).map_err(|_| Failure::upstream())?;
        if native {
            let format = endpoint.api.chat_format().expect("chat response");
            let (payload, usage) = super::native::response(payload, &public_model, format)?;
            if let Some(attempt) = attempt.as_mut()
                && let Some(usage) = usage.as_ref()
            {
                attempt.observe(usage).map_err(|_| Failure::upstream())?;
            }
            if let Some(mut attempt) = attempt.take() {
                attempt.complete();
            }
            return Ok(json_response(StatusCode::OK, payload));
        }
        let payload = match workload {
            Workload::Chat => {
                let upstream_format = provider.api.chat_format().expect("chat response");
                let downstream_format = endpoint.api.chat_format().expect("chat response");
                let mut response = match upstream_format {
                    ChatFormat::Responses => openai::responses::decode_chat_response(payload),
                    ChatFormat::ChatCompletions => openai::decode_chat_response(payload),
                    ChatFormat::Messages => anthropic::decode_chat_response(payload),
                    ChatFormat::GenerateContent => gemini::decode_chat_response(payload),
                }
                .map_err(|_| Failure::upstream())?;
                if let Some(attempt) = attempt.as_mut()
                    && let Some(usage) = response.usage.as_ref()
                {
                    attempt.observe(usage).map_err(|_| Failure::upstream())?;
                }
                if let Some(mut attempt) = attempt.take() {
                    attempt.complete();
                }
                response.model = public_model;
                match downstream_format {
                    ChatFormat::Responses => openai::responses::encode_chat_response(&response),
                    ChatFormat::ChatCompletions => openai::encode_chat_response(&response),
                    ChatFormat::Messages => anthropic::encode_chat_response(&response),
                    ChatFormat::GenerateContent => gemini::encode_chat_response(&response),
                }
            }
            Workload::Embedding => {
                let mut response =
                    openai::decode_embedding_response(payload).map_err(|_| Failure::upstream())?;
                if let Some(attempt) = attempt.as_mut() {
                    attempt
                        .observe_embedding(&response.usage)
                        .map_err(|_| Failure::upstream())?;
                }
                if let Some(mut attempt) = attempt.take() {
                    attempt.complete();
                }
                response.model = public_model;
                openai::encode_embedding_response(&response)
            }
        }
        .map_err(|_| Failure::upstream())?;
        Ok(json_response(StatusCode::OK, payload))
    }
}
