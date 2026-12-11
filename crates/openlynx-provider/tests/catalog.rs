use openlynx_provider::catalog::{Catalog, MAX_CACHE_BYTES};
use openlynx_provider::{PROVIDERS, Provider};
use serde_json::{Map, Value, json};

fn feed_value() -> Value {
    let mut root = Map::new();
    let first = PROVIDERS[0];
    root.insert(
        first.id.into(),
        json!({
            "id": first.id,
            "name": "Remote name",
            "env": ["OTHER_KEY"],
            "api": "https://example.com",
            "models": {
                "~openai/gpt-sol-latest": {
                    "id": "~openai/gpt-sol-latest",
                    "type": "chat",
                    "name": "GPT",
                    "limit": {"context": 128000, "output": 16384},
                    "capabilities": {"reasoning": {"supported": true}, "tools": {"supported": true}},
                    "modalities": {"input": ["text", "image/png"]},
                    "api": {"chat-completions": {"base_url": "https://example.com/v1"}}
                },
                "google/gemma-4-31b-it:free": {
                    "id": "google/gemma-4-31b-it:free",
                    "type": "chat",
                    "modalities": {"input": ["text"]},
                    "api": {"chat-completions": {"base_url": "https://example.com/v1"}}
                },
                "ignored-video": {
                    "id": "ignored-video",
                    "type": "video",
                    "api": {"videos": {"base_url": "https://example.com/v1"}}
                },
                "ignored-deprecated": {
                    "id": "ignored-deprecated",
                    "type": "chat",
                    "status": "deprecated",
                    "api": {"chat-completions": {"base_url": "https://example.com/v1"}}
                }
            }
        }),
    );
    root.insert("other".into(), json!({"models": {"extra": null}}));
    for provider in &PROVIDERS[1..] {
        root.insert(
            provider.id.into(),
            json!({
                "id": provider.id,
                "models": {
                    "sample-model": {
                        "id": "sample-model",
                        "type": "chat",
                        "api": {"chat-completions": {"base_url": "https://example.com/v1"}}
                    }
                }
            }),
        );
    }
    Value::Object(root)
}

fn feed() -> String {
    feed_value().to_string()
}

fn expected_entry(provider: &Provider, models: Value) -> Value {
    let mut obj = Map::new();
    obj.insert("id".into(), json!(provider.id));
    obj.insert("name".into(), json!(provider.name));
    if let Some(doc) = provider.doc {
        obj.insert("doc".into(), json!(doc));
    }
    if let Some(key_env) = provider.key_env {
        obj.insert("key_env".into(), json!(key_env));
    }
    obj.insert("models".into(), models);
    Value::Object(obj)
}

fn expected() -> Value {
    let rows = PROVIDERS
        .iter()
        .enumerate()
        .map(|(index, provider)| {
            let models = if index == 0 {
                json!([
                    {"id": "google/gemma-4-31b-it:free", "type": "chat", "apis": ["chat-completions"]},
                    {"id": "~openai/gpt-sol-latest", "type": "chat", "apis": ["chat-completions"], "context": 128000, "output": 16384, "reasoning": true, "tools": true, "vision": true}
                ])
            } else {
                json!([{"id": "sample-model", "type": "chat", "apis": ["chat-completions"]}])
            };
            expected_entry(provider, models)
        })
        .collect();
    Value::Array(rows)
}

#[test]
fn projects_model_ids_without_importing_upstream_metadata() {
    let catalog = Catalog::from_models_dev(feed().as_bytes()).unwrap();
    assert_eq!(serde_json::to_value(catalog).unwrap(), expected());
}

#[test]
fn bundled_catalog_preserves_the_offline_suggestions() {
    let bundled = serde_json::to_value(Catalog::bundled()).unwrap();
    for (row, provider) in bundled.as_array().unwrap().iter().zip(PROVIDERS) {
        let models: Vec<_> = provider
            .models
            .iter()
            .map(openlynx_provider::catalog::CatalogModel::from)
            .collect();
        assert_eq!(row, &expected_entry(provider, json!(models)));
    }
    assert_eq!(bundled.as_array().unwrap().len(), PROVIDERS.len());
    let restored = Catalog::from_cache(&bundled.to_string()).unwrap();
    assert_eq!(serde_json::to_value(restored).unwrap(), bundled);
}

#[test]
fn missing_or_malformed_supported_providers_invalidate_the_update() {
    let target = PROVIDERS[0].id;
    let mut source = feed_value();
    source.as_object_mut().unwrap().remove(target);
    assert!(Catalog::from_models_dev(&serde_json::to_vec(&source).unwrap()).is_err());
    for provider in [
        json!({"id":target,"models":{}}),
        json!({"models":{"model":{"id":"model"}}}),
        json!({"id":"other","models":{"model":{"id":"model"}}}),
        json!({"id":target,"models":["model"]}),
        json!([target, {"model":{"id":"model"}}]),
        json!({"id":target,"models":{"model":{"id":"other"}}}),
        json!({"id":target,"models":{"model":{}}}),
        json!({"id":target,"models":{"model":["model"]}}),
        json!({"id":target,"models":{"":{"id":""}}}),
        json!({"id":target,"models":{" padded":{"id":" padded"}}}),
        json!({"id":target,"models":{"bad\nmodel":{"id":"bad\nmodel"}}}),
    ] {
        source[target] = provider;
        assert!(
            Catalog::from_models_dev(&serde_json::to_vec(&source).unwrap()).is_err(),
            "{}",
            source[target]
        );
    }
    assert!(Catalog::from_models_dev(b"[").is_err());
    assert!(Catalog::from_models_dev(format!("{} []", feed()).as_bytes()).is_err());
}

#[test]
fn duplicate_source_keys_invalidate_the_update() {
    let first = PROVIDERS[0].id;
    let raw = feed();
    let repeated_provider = raw.replacen(
        r#""other":"#,
        &format!(
            r#""{first}":{{"id":"{first}","models":{{"mirror":{{"id":"mirror"}}}}}},"other":"#
        ),
        1,
    );
    assert!(Catalog::from_models_dev(repeated_provider.as_bytes()).is_err());
    let repeated_model = raw.replacen(
        r#""~openai/gpt-sol-latest":{"#,
        r#""~openai/gpt-sol-latest":{"id":"~openai/gpt-sol-latest","type":"chat"},"~openai/gpt-sol-latest":{"#,
        1,
    );
    assert_ne!(repeated_model, raw);
    assert!(Catalog::from_models_dev(repeated_model.as_bytes()).is_err());
}

#[test]
fn cache_reload_restores_local_provider_order_and_exact_suggestions() {
    let mut cache = expected();
    cache.as_array_mut().unwrap().reverse();
    let restored = Catalog::from_cache(&cache.to_string()).unwrap();
    assert_eq!(serde_json::to_value(restored).unwrap(), expected());
}

#[test]
fn retains_accepted_suggestions_in_order_and_requires_each_provider() {
    let target_idx = PROVIDERS.iter().position(|p| p.id == "google").unwrap_or(0);
    let target_id = PROVIDERS[target_idx].id;
    let mut cache = expected();
    cache[target_idx]["models"] = json!([
        {"id":"models/gemini-pro","type":"chat"},
        {"id":"unsupported/path","type":"chat"},
        {"id":"gemini-flash","type":"chat"}
    ]);
    let catalog = Catalog::from_cache(&cache.to_string()).unwrap();
    let filtered = catalog
        .clone()
        .retain_supported(|provider, id| provider != target_id || id != "unsupported/path")
        .unwrap();
    cache[target_idx]["models"] = json!([
        {"id":"models/gemini-pro","type":"chat"},
        {"id":"gemini-flash","type":"chat"}
    ]);
    assert_eq!(serde_json::to_value(filtered).unwrap(), cache);
    assert!(
        catalog
            .retain_supported(|provider, _| provider != target_id)
            .is_err()
    );
}

#[test]
fn rejects_invalid_cache_rows_and_model_identities() {
    let first = PROVIDERS[0];
    let mut invalid_rows = vec![
        expected_entry(first, json!([{"id":"repeated"},{"id":"repeated"}])),
        expected_entry(first, json!([])),
        expected_entry(first, json!([{"id":"\u{7f}"}])),
        expected_entry(first, json!([{"id":""}])),
        json!({"id":first.id,"name":"untrusted","doc":first.doc,"key_env":first.key_env,"models":[{"id":"a"}]}),
        json!({"id":"other","name":"Other","models":[{"id":"a"}]}),
        json!([first.id, first.name, ["a"]]),
    ];
    let mut extra_field = expected_entry(first, json!([{"id":"a"}]));
    extra_field
        .as_object_mut()
        .unwrap()
        .insert("api".into(), json!("https://example.com"));
    invalid_rows.push(extra_field);
    if let Some(other) = PROVIDERS.get(1) {
        invalid_rows.push(expected_entry(other, json!([{"id":"a"}])));
    }
    for invalid in invalid_rows {
        let mut cache = expected();
        cache[0] = invalid;
        assert!(
            Catalog::from_cache(&cache.to_string()).is_err(),
            "{}",
            cache[0]
        );
    }
    let mut missing = expected();
    missing.as_array_mut().unwrap().pop();
    assert!(Catalog::from_cache(&missing.to_string()).is_err());
    assert!(Catalog::from_cache(&feed()).is_err());
}

#[test]
fn oversized_model_projection_and_cached_text_are_rejected() {
    let oversized = "m".repeat(MAX_CACHE_BYTES);
    let source = feed().replace("~openai/gpt-sol-latest", &oversized);
    assert!(Catalog::from_models_dev(source.as_bytes()).is_err());
    let cache = format!("{}{}", expected(), " ".repeat(MAX_CACHE_BYTES));
    assert!(Catalog::from_cache(&cache).is_err());
}
