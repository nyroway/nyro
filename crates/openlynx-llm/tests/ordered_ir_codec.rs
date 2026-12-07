use openlynx_llm::{
    codec::{anthropic, gemini, openai},
    ir::{ChatEvent, Content, MessageItem, PartDelta, PositionedDelta, StreamItem, StreamPosition},
};
use serde_json::{Value, json};

#[test]
fn ordered_messages_keep_nested_content_and_reject_unrepresentable_projection() {
    let wire = json!({"model":"m","max_tokens":100,"messages":[{"role":"assistant","content":[{"type":"text","text":"first"},{"type":"text","text":"second"}],"tool_calls":[{"type":"function","id":"a","function":{"name":"lookup","arguments":"{}"}},{"type":"function","id":"b","function":{"name":"lookup","arguments":"{}"}}]}]});
    let mut request = openai::decode_chat(wire.clone()).unwrap();
    assert_eq!(openai::encode_chat(&request).unwrap(), wire);
    assert!(matches!(
        request.messages[0].items[0],
        MessageItem::Content(Content::Parts(_))
    ));
    let serialized = serde_json::to_value(&request.messages[0]).unwrap();
    assert!(serialized.get("content").is_none());
    assert!(serialized.get("tool_calls").is_none());
    assert_eq!(serialized["items"][2]["value"]["id"], "b");

    request.messages[0]
        .items
        .push(MessageItem::Content(Content::Text("after tools".into())));
    let results = openai::decode_chat(json!({"model":"m","messages":[
        {"role":"tool","tool_call_id":"a","content":"ok"},
        {"role":"tool","tool_call_id":"b","content":"ok"}
    ]}))
    .unwrap();
    request.messages.extend(results.messages);
    assert!(openai::encode_chat(&request).is_err());
    for result in [
        openai::responses::encode_chat(&request),
        anthropic::encode_chat(&request),
        gemini::encode_chat(&request),
    ] {
        assert!(
            result.is_ok(),
            "ordered content must remain representable: {result:?}"
        );
    }
}

fn chunk(delta: Value) -> Value {
    json!({"id":"c","object":"chat.completion.chunk","created":0,"model":"m","choices":[{"index":0,"delta":delta,"finish_reason":null}]})
}

#[test]
fn chat_rejects_tool_call_fields_on_non_assistant_even_when_empty() {
    for role in ["user", "system", "developer", "tool"] {
        let mut message = json!({"role":role,"content":"text","tool_calls":[]});
        if role == "tool" {
            message["tool_call_id"] = json!("a");
        }
        assert!(
            openai::decode_chat(json!({"model":"m","messages":[message]})).is_err(),
            "role {role}"
        );
    }
}

#[test]
fn chat_field_slots_preserve_parallel_tool_indices_and_wire_round_trip() {
    let first = chunk(
        json!({"role":"assistant","content":"","tool_calls":[{"index":1,"id":"b","type":"function","function":{"name":"lookup","arguments":"{"}},{"index":0,"id":"a","type":"function","function":{"name":"lookup","arguments":"{}"}}]}),
    );
    let event = openai::decode_chat_event(&first.to_string()).unwrap();
    let ChatEvent::Chunk(decoded) = &event else {
        panic!("expected chunk")
    };
    let events = &decoded.choices[0].delta.events;
    assert_eq!(
        events[0].position,
        StreamPosition {
            item: StreamItem::OpenAiMessage,
            part: 0
        }
    );
    assert_eq!(events[1].position.item, StreamItem::OpenAiTool(1));
    assert_eq!(events[2].position.item, StreamItem::OpenAiTool(0));
    let output = openai::encode_chat_event(&event, "m").unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(output.strip_prefix("data: ").unwrap()).unwrap(),
        first
    );

    let later = chunk(json!({"tool_calls":[{"index":1,"function":{"arguments":"}"}}]}));
    let ChatEvent::Chunk(decoded) = openai::decode_chat_event(&later.to_string()).unwrap() else {
        panic!("expected chunk")
    };
    assert_eq!(
        decoded.choices[0].delta.events[0].position.item,
        StreamItem::OpenAiTool(1)
    );
}

#[test]
fn chat_encoder_rejects_mismatched_slots_and_does_not_reorder_ordered_events() {
    let original = chunk(json!({"tool_calls":[{"index":1,"function":{"arguments":"{}"}}]}));
    let ChatEvent::Chunk(mut decoded) = openai::decode_chat_event(&original.to_string()).unwrap()
    else {
        panic!("expected chunk")
    };
    decoded.choices[0].delta.events[0].position.item = StreamItem::OpenAiTool(0);
    assert!(openai::encode_chat_event(&ChatEvent::Chunk(decoded.clone()), "m").is_err());

    decoded.choices[0].delta.events[0].position.item = StreamItem::Ordered(0);
    decoded.choices[0].delta.events.push(PositionedDelta {
        position: StreamPosition {
            item: StreamItem::Ordered(1),
            part: 0,
        },
        delta: PartDelta::Text("after call".into()),
    });
    assert!(openai::encode_chat_event(&ChatEvent::Chunk(decoded), "m").is_err());
}

fn ordered_event(item: u32, delta: PartDelta) -> ChatEvent {
    let ChatEvent::Chunk(mut event) =
        openai::decode_chat_event(&chunk(json!({})).to_string()).unwrap()
    else {
        unreachable!()
    };
    event.choices[0].delta.events.push(PositionedDelta {
        position: StreamPosition {
            item: StreamItem::Ordered(item),
            part: 0,
        },
        delta,
    });
    ChatEvent::Chunk(event)
}

#[test]
fn chat_stateful_projection_rejects_later_text_after_tool_and_incomplete_parts() {
    use openlynx_llm::ir::StreamPartKind;
    let mut encoder = openai::StreamEncoder::with_limit("m".into(), 4096);
    for delta in [
        PartDelta::Start(StreamPartKind::Text),
        PartDelta::Text("before".into()),
        PartDelta::End,
    ] {
        encoder.push(&ordered_event(0, delta)).unwrap();
    }
    encoder
        .push(&ordered_event(
            1,
            PartDelta::Start(StreamPartKind::ToolCall),
        ))
        .unwrap();
    let ChatEvent::Chunk(call) = openai::decode_chat_event(&chunk(json!({"tool_calls":[{"index":0,"id":"a","type":"function","function":{"name":"lookup","arguments":"{}"}}]})).to_string()).unwrap() else { unreachable!() };
    encoder
        .push(&ordered_event(
            1,
            call.choices[0].delta.events[0].delta.clone(),
        ))
        .unwrap();
    encoder.push(&ordered_event(1, PartDelta::End)).unwrap();
    assert!(
        encoder
            .push(&ordered_event(2, PartDelta::Start(StreamPartKind::Text)))
            .is_err()
    );
    assert!(encoder.push(&ChatEvent::Done).is_err());
    for first in [PartDelta::End, PartDelta::Text("missing start".into())] {
        assert!(
            openai::StreamEncoder::with_limit("m".into(), 4096)
                .push(&ordered_event(0, first))
                .is_err()
        );
    }
    let mut encoder = openai::StreamEncoder::with_limit("m".into(), 4096);
    encoder
        .push(&ordered_event(0, PartDelta::Start(StreamPartKind::Text)))
        .unwrap();
    assert!(encoder.push(&ChatEvent::Done).is_err());
}

#[test]
fn chat_stateful_projection_keeps_native_parallel_slots() {
    let mut encoder = openai::StreamEncoder::with_limit("m".into(), 4096);
    for delta in [
        json!({"tool_calls":[{"index":1,"id":"b","type":"function","function":{"name":"lookup","arguments":"{"}},{"index":0,"id":"a","type":"function","function":{"name":"lookup","arguments":"{}"}}]}),
        json!({"content":"native field","tool_calls":[{"index":1,"function":{"arguments":"}"}}]}),
    ] {
        let wire = chunk(delta);
        let event = openai::decode_chat_event(&wire.to_string()).unwrap();
        let encoded = encoder.push(&event).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(encoded.strip_prefix("data: ").unwrap()).unwrap(),
            wire
        );
    }
    encoder.push(&ChatEvent::Done).unwrap();
}

#[test]
fn chat_stream_budget_covers_all_choices_together() {
    let mut encoder = openai::StreamEncoder::with_limit("m".into(), 4096);
    let mut rejected = false;
    for index in 0..8 {
        for tool in 0..8 {
            let mut wire = chunk(
                json!({"tool_calls":[{"index":tool,"id":format!("c{tool}"),"type":"function","function":{"name":"f","arguments":"{}"}}]}),
            );
            wire["choices"][0]["index"] = json!(index);
            if encoder
                .push(&openai::decode_chat_event(&wire.to_string()).unwrap())
                .is_err()
            {
                rejected = true;
                break;
            }
        }
        if rejected {
            break;
        }
    }
    assert!(
        rejected,
        "individually small choices must share one state budget"
    );
}

#[test]
fn chat_rejects_payload_that_would_overtake_earlier_content() {
    use openlynx_llm::ir::{ResponsesItemStart, StreamPartKind};
    for container in [false, true] {
        let mut encoder = openai::StreamEncoder::with_limit("m".into(), 4096);
        if container {
            encoder
                .push(&ordered_event(
                    0,
                    PartDelta::ResponsesItemStart(ResponsesItemStart::Message { id: "a".into() }),
                ))
                .unwrap();
            encoder
                .push(&ordered_event(
                    1,
                    PartDelta::ResponsesItemStart(ResponsesItemStart::Message { id: "b".into() }),
                ))
                .unwrap();
        } else {
            encoder
                .push(&ordered_event(0, PartDelta::Start(StreamPartKind::Text)))
                .unwrap();
        }
        encoder
            .push(&ordered_event(1, PartDelta::Start(StreamPartKind::Text)))
            .unwrap();
        assert!(
            encoder
                .push(&ordered_event(1, PartDelta::Text("later".into())))
                .is_err()
        );
    }
}

#[test]
fn chat_rejects_mixed_position_domains_in_both_directions() {
    use openlynx_llm::ir::StreamPartKind;
    let native =
        openai::decode_chat_event(&chunk(json!({"content":"native"})).to_string()).unwrap();
    let explicit = ordered_event(0, PartDelta::Start(StreamPartKind::Text));
    for (first, second) in [(&native, &explicit), (&explicit, &native)] {
        let mut encoder = openai::StreamEncoder::with_limit("m".into(), 4096);
        encoder.push(first).unwrap();
        assert!(encoder.push(second).is_err());
    }
}

#[test]
fn chat_rejects_reopening_or_appending_to_completed_container() {
    use openlynx_llm::ir::{ResponsesItemStart, StreamPartKind};
    use openlynx_protocol::openai::responses::ItemStatus;
    for reopen in [false, true] {
        let mut encoder = openai::StreamEncoder::with_limit("m".into(), 4096);
        encoder
            .push(&ordered_event(
                0,
                PartDelta::ResponsesItemStart(ResponsesItemStart::Message { id: "a".into() }),
            ))
            .unwrap();
        encoder
            .push(&ordered_event(
                0,
                PartDelta::ResponsesItemEnd(ItemStatus::Completed),
            ))
            .unwrap();
        let delta = if reopen {
            PartDelta::ResponsesItemStart(ResponsesItemStart::Message { id: "a".into() })
        } else {
            PartDelta::Start(StreamPartKind::Text)
        };
        assert!(encoder.push(&ordered_event(0, delta)).is_err());
    }
}
