use openlynx_provider::catalog::{Catalog, MAX_CACHE_BYTES};
use serde_json::{Value, json};

const FEED: &str = r#"{
    "openrouter": {
        "id": "openrouter", "name": "Remote name", "env": ["OTHER_KEY"], "api": "https://example.com",
        "models": {
            "~openai/gpt-sol-latest": {"id":"~openai/gpt-sol-latest","name":"GPT","provider":{"headers":{"example":"value"}}},
            "google/gemma-4-31b-it:free": {"id":"google/gemma-4-31b-it:free","modalities":{"input":["text"]}}
        }
    },
    "other": {"models": {"extra": null}},
    "openai": {"id":"openai","models":{"gpt-5-mini":{"id":"gpt-5-mini"}}},
    "google": {"id":"google","models":{"gemini-2.5-flash":{"id":"gemini-2.5-flash"}}},
    "deepseek": {"id":"deepseek","models":{"deepseek-v4-pro":{"id":"deepseek-v4-pro"}}},
    "anthropic": {"id":"anthropic","models":{"claude-sonnet-4-6":{"id":"claude-sonnet-4-6"}}}
}"#;

fn expected() -> Value {
    json!([
        {"id":"anthropic","name":"Anthropic","models":["claude-sonnet-4-6"]},
        {"id":"deepseek","name":"DeepSeek","models":["deepseek-v4-pro"]},
        {"id":"google","name":"Google","models":["gemini-2.5-flash"]},
        {"id":"openai","name":"OpenAI","models":["gpt-5-mini"]},
        {"id":"openrouter","name":"OpenRouter","models":["google/gemma-4-31b-it:free","~openai/gpt-sol-latest"]}
    ])
}

#[test]
fn projects_model_ids_without_importing_upstream_metadata() {
    let catalog = Catalog::from_models_dev(FEED.as_bytes()).unwrap();
    assert_eq!(serde_json::to_value(catalog).unwrap(), expected());
}

#[test]
fn bundled_catalog_preserves_the_offline_suggestions() {
    let bundled = serde_json::to_value(Catalog::bundled()).unwrap();
    for (row, provider) in bundled
        .as_array()
        .unwrap()
        .iter()
        .zip(openlynx_provider::PROVIDERS)
    {
        assert_eq!(
            row,
            &json!({"id": provider.id, "name": provider.name, "models": provider.models})
        );
    }
    assert_eq!(
        bundled.as_array().unwrap().len(),
        openlynx_provider::PROVIDERS.len()
    );
    let restored = Catalog::from_cache(&bundled.to_string()).unwrap();
    assert_eq!(serde_json::to_value(restored).unwrap(), bundled);
}

#[test]
fn missing_or_malformed_supported_providers_invalidate_the_update() {
    let mut source: Value = serde_json::from_str(FEED).unwrap();
    source.as_object_mut().unwrap().remove("openai");
    assert!(Catalog::from_models_dev(&serde_json::to_vec(&source).unwrap()).is_err());
    for provider in [
        json!({"id":"openai","models":{}}),
        json!({"models":{"model":{"id":"model"}}}),
        json!({"id":"other","models":{"model":{"id":"model"}}}),
        json!({"id":"openai","models":["model"]}),
        json!(["openai", {"model":{"id":"model"}}]),
        json!({"id":"openai","models":{"model":{"id":"other"}}}),
        json!({"id":"openai","models":{"model":{}}}),
        json!({"id":"openai","models":{"model":["model"]}}),
        json!({"id":"openai","models":{"":{"id":""}}}),
        json!({"id":"openai","models":{" padded":{"id":" padded"}}}),
        json!({"id":"openai","models":{"bad\nmodel":{"id":"bad\nmodel"}}}),
    ] {
        source["openai"] = provider;
        assert!(
            Catalog::from_models_dev(&serde_json::to_vec(&source).unwrap()).is_err(),
            "{}",
            source["openai"]
        );
    }
    assert!(Catalog::from_models_dev(b"[").is_err());
    assert!(Catalog::from_models_dev(format!("{FEED} []").as_bytes()).is_err());
}

#[test]
fn duplicate_source_keys_invalidate_the_update() {
    let repeated_provider = FEED.replacen(
        r#""other":"#,
        r#""openai":{"id":"openai","models":{"mirror":{"id":"mirror"}}},"other":"#,
        1,
    );
    assert!(Catalog::from_models_dev(repeated_provider.as_bytes()).is_err());
    let repeated_model = FEED.replace(
        r#""gpt-5-mini":{"id":"gpt-5-mini"}"#,
        r#""gpt-5-mini":{"id":"gpt-5-mini"},"gpt-5-mini":{"id":"gpt-5-mini"}"#,
    );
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
    let mut cache = expected();
    cache[2]["models"] = json!(["models/gemini-pro", "unsupported/path", "gemini-flash"]);
    let catalog = Catalog::from_cache(&cache.to_string()).unwrap();
    let filtered = catalog
        .clone()
        .retain_supported(|provider, id| provider != "google" || id != "unsupported/path")
        .unwrap();
    cache[2]["models"] = json!(["models/gemini-pro", "gemini-flash"]);
    assert_eq!(serde_json::to_value(filtered).unwrap(), cache);
    assert!(
        catalog
            .retain_supported(|provider, _| provider != "google")
            .is_err()
    );
}

#[test]
fn rejects_invalid_cache_rows_and_model_identities() {
    for invalid in [
        json!({"id":"anthropic","name":"Anthropic","models":["repeated","repeated"]}),
        json!({"id":"anthropic","name":"Anthropic","models":[]}),
        json!({"id":"anthropic","name":"Anthropic","models":["\u{7f}"]}),
        json!({"id":"anthropic","name":"Anthropic","models":[""]}),
        json!({"id":"anthropic","name":"untrusted","models":["a"]}),
        json!({"id":"other","name":"Other","models":["a"]}),
        json!({"id":"google","name":"Google","models":["a"]}),
        json!({"id":"anthropic","name":"Anthropic","models":["a"],"api":"https://example.com"}),
        json!(["anthropic", "Anthropic", ["a"]]),
    ] {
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
    assert!(Catalog::from_cache(FEED).is_err());
}

#[test]
fn oversized_model_projection_and_cached_text_are_rejected() {
    let oversized = "m".repeat(MAX_CACHE_BYTES);
    let source = FEED.replace("gpt-5-mini", &oversized);
    assert!(Catalog::from_models_dev(source.as_bytes()).is_err());
    let cache = format!("{}{}", expected(), " ".repeat(MAX_CACHE_BYTES));
    assert!(Catalog::from_cache(&cache).is_err());
}
