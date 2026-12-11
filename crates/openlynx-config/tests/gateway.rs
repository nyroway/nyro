use openlynx_config::gateway::{
    Compiled, Config, MAX_CONFIG_BYTES, Mcp, Model, Provider, StoredConfig, accepts_catalog_model,
    validate_client_key,
};

const CUSTOM: &str =
    "models: [{id: openlynx/team/model, api_base: env.ENDPOINT, api_key: env.UPSTREAM}]";

#[test]
fn documented_example_compiles_offline() {
    let example = include_str!("../../../docs/standalone/openlynx.yaml");
    let config = Config::from_yaml_with(example, |name| {
        Some(match name {
            "MY_CHAT_ENDPOINT" => "https://example.org/v1/responses".into(),
            _ => format!("value-for-{name}"),
        })
    })
    .unwrap()
    .compile(|| panic!("the example configures a client key"))
    .unwrap();
    assert_eq!(
        config
            .llm
            .models
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["deepseek-flash", "my-chat"]
    );
    assert_eq!(config.mcp.servers["docs"].allowed_tools, ["search"]);
}

fn load(yaml: &str) -> anyhow::Result<Compiled> {
    Config::from_yaml_with(yaml, |name| match name {
        "ENDPOINT" => Some("http://localhost:4321/prefix/messages?version=2".into()),
        "UPSTREAM" => Some("test-upstream".into()),
        _ => None,
    })?
    .compile(|| Ok("test-local-default".into()))
}

#[test]
fn minimal_custom_gateway_uses_one_target_and_a_separate_client_key() {
    let config = load(CUSTOM).unwrap();
    let model = &config.llm.models["team/model"];
    assert_eq!(model.backends.len(), 1);
    assert_eq!(model.backends[0].upstream_model, "team/model");
    let provider = &config.llm.providers[&model.backends[0].provider];
    assert_eq!(
        provider.endpoints[0].api(),
        openlynx_llm::config::Api::Messages
    );
    assert_eq!(provider.base_url, "http://localhost:4321");
    assert_eq!(
        String::from(provider.endpoints[0].clone()),
        "/prefix/messages?version=2"
    );
    assert!(config.keys.authenticate("test-upstream").is_err());
    assert!(config.keys.authenticate("test-local-default").is_ok());
}

#[test]
fn named_models_share_one_custom_upstream_and_keep_their_own_model_names() {
    let config = load(
        "providers:
  - {id: local-lab, api_base: env.ENDPOINT, api_key: env.UPSTREAM}
models: [{id: local-lab/alpha}, {id: local-lab/team/beta}]",
    )
    .unwrap();
    assert_eq!(config.llm.providers.len(), 1);
    let provider = &config.llm.providers["local-lab"];
    assert_eq!(
        provider.endpoints[0].api(),
        openlynx_llm::config::Api::Messages
    );
    assert_eq!(provider.api_key.as_deref(), Some("test-upstream"));
    assert!(provider.auth.is_none());
    assert_eq!(
        String::from(provider.endpoints[0].clone()),
        "/prefix/messages?version=2"
    );
    for name in ["alpha", "team/beta"] {
        let backend = &config.llm.models[name].backends[0];
        assert_eq!(backend.provider, "local-lab");
        assert_eq!(backend.upstream_model, name);
    }
}

#[test]
fn custom_provider_display_names_are_independent_of_routing_ids() {
    let yaml = "providers:
  - {id: east, name: 实验室网关, api_base: env.ENDPOINT, api_key: env.UPSTREAM}
  - {id: west, name: 实验室网关, api_base: env.ENDPOINT, api_key: env.UPSTREAM}
models: [{id: east/team/chat}, {id: west/fast}]";
    for config in [yaml.to_owned(), yaml.replace(", name: 实验室网关", "")] {
        let compiled = load(&config).unwrap();
        assert_eq!(compiled.llm.providers.len(), 2);
        for (model, provider) in [("team/chat", "east"), ("fast", "west")] {
            let backend = &compiled.llm.models[model].backends[0];
            assert_eq!(backend.provider, provider);
            assert_eq!(backend.upstream_model, model);
        }
    }
    let builtin = "providers: [{id: openai, name: Other, api_key: key}]\nmodels: [{id: openai/m}]";
    assert!(
        load(builtin)
            .err()
            .unwrap()
            .to_string()
            .contains("custom providers")
    );
}

#[test]
fn custom_providers_validate_ids_destinations_and_credential_overrides() {
    let valid =
        "providers: [{id: lab, api_base: env.ENDPOINT, api_key: key}]\nmodels: [{id: lab/m}]";
    for id in [
        "openlynx",
        "openai",
        "lab/another",
        "Lab",
        "..",
        "two ids",
        "",
    ] {
        assert!(
            load(
                &valid
                    .replace("id: lab,", &format!("id: '{id}',"))
                    .replace("lab/m", &format!("{id}/m"))
            )
            .is_err(),
            "{id}"
        );
    }
    for replacement in [
        "api_base: https://example.test/v1",
        "api_base: env.ENDPOINT, auth: {type: header, name: 'Bad Header'}",
        "api_base: env.ENDPOINT, auth: {type: header}",
        "api_base: env.ENDPOINT, auth: {type: unknown}",
        "api_base: env.ENDPOINT, auth: {type: bearer, name: unexpected}",
    ] {
        assert!(
            load(&valid.replace("api_base: env.ENDPOINT", replacement)).is_err(),
            "{replacement}"
        );
    }
    assert!(load("providers: [{id: openai, api_key: key, auth: {type: bearer}}]\nmodels: [{id: openai/m}]").is_err());
    assert!(load(&valid.replace("id: lab/m", "id: lab/m, api_key: second")).is_err());
    assert!(load(&valid.replace("id: lab/m", "id: lab/m, api_base: env.ENDPOINT")).is_err());
}

#[test]
fn named_gemini_template_uses_and_validates_each_model_id() {
    let yaml = "providers: [{id: lab, api_base: 'https://example.test/v1beta/models/{model}:generateContent', api_key: key}]
models: [{id: lab/fast}, {id: lab/models/large}]";
    let config = load(yaml).unwrap();
    assert!(config.llm.providers["lab"].endpoints[0].uses_backend_model());
    assert!(load(&yaml.replace("lab/models/large", "lab/team/large")).is_err());
}

#[test]
fn personal_mcp_services_share_client_keys_and_keep_their_own_tools() {
    let mcps = "mcps:
  - {id: search, url: 'https://tools.example/mcp', api_key: env.UPSTREAM, allowed_tools: [find]}
  - {id: docs, url: 'https://tools.example/mcp', allowed_tools: [read]}";
    for (yaml, model_count) in [(mcps.to_owned(), 0), (format!("{CUSTOM}\n{mcps}"), 1)] {
        let compiled = load(&yaml).unwrap();
        assert_eq!(compiled.llm.models.len(), model_count);
        assert!(compiled.llm_policies.require_client_key);
        let subject = compiled.keys.authenticate("test-local-default").unwrap();
        assert!(compiled.keys.authenticate("test-upstream").is_err());
        let services = compiled.mcp.servers;
        let search = &services["search"];
        assert_eq!(search.url, "https://tools.example/mcp");
        assert_eq!(search.bearer_token.as_deref(), Some("test-upstream"));
        assert_eq!(search.allowed_tools, ["find"]);
        assert_eq!(search.subjects, [subject.id.as_str()]);
        let docs = &services["docs"];
        assert!(docs.bearer_token.is_none());
        assert_eq!(docs.allowed_tools, ["read"]);
        assert_eq!(docs.subjects, search.subjects);
    }
}

#[test]
fn invalid_personal_mcp_resources_fail_before_creating_a_client_key() {
    for (yaml, reason) in [
        ("{}", "at least one"),
        ("models: []\nmcps: []", "at least one"),
        ("mcps: [{id: s, allowed_tools: [read]}]", "url"),
        (
            "mcps: [{id: s, url: 'https://example.test/mcp'}]",
            "allowed_tools",
        ),
        (
            "mcps: [{id: s, url: 'https://example.test/mcp', allowed_tools: []}]",
            "allowed_tools",
        ),
        (
            "mcps: [{id: s, url: 'https://example.test/mcp', allowed_tools: ['*']}]",
            "allowed_tools",
        ),
        (
            "mcps: [{id: s, url: 'https://example.test/mcp', allowed_tools: [read, read]}]",
            "allowed_tools",
        ),
        (
            "mcps: [{id: s/bad, url: 'https://example.test/mcp', allowed_tools: [read]}]",
            "ID",
        ),
        (
            "mcps: [{id: s, url: 'https://example.test/mcp?key=private-marker', allowed_tools: [read]}]",
            "URL",
        ),
        (
            "mcps: [{id: s, url: 'https://example.test/mcp', api_key: 'private-marker token', allowed_tools: [read]}]",
            "token",
        ),
        (
            "mcps: [{id: s, url: 'https://example.test/mcp', api_key: env.MISSING, allowed_tools: [read]}]",
            "MISSING",
        ),
        (
            "mcps: [{id: s, url: 'https://example.test/mcp', allowed_tools: [a]}, {id: s, url: 'https://example.test/mcp', allowed_tools: [b]}]",
            "duplicate MCP",
        ),
    ] {
        let err = Config::from_yaml_with(yaml, |_| None)
            .and_then(|config| config.compile(|| panic!("invalid resources must not create a key")))
            .err()
            .expect("invalid MCP configuration");
        let message = err.to_string();
        assert!(message.contains(reason), "expected {reason}: {message}");
        assert!(!message.contains("private-marker"));
    }
}

#[test]
fn file_errors_are_actionable_and_never_include_key_values() {
    for (yaml, expected) in [
        ("models: [{id: m, api_key: test-private-key}]", "api_base"),
        (
            "models: [{id: m, api_base: https://example.org/messages}]",
            "api_key",
        ),
        (
            "models: [{id: m, api_base: https://example.org, api_key: test-private-key}]",
            "api_base",
        ),
        ("models: [{id: m, api_key: env.MISSING}]", "MISSING"),
        (
            "models: [{id: m, api_key: env.1wrong}]",
            "environment variable reference",
        ),
        ("models: [{id: deepseek/m}]", "undeclared provider"),
        (
            "providers: [{id: other, api_key: test-private-key}]\nmodels: [{id: other/m}]",
            "custom provider requires api_base",
        ),
        (
            "providers: [{id: deepseek, api_key: test-private-key}]\nmodels: [{id: deepseek/m}, {id: openlynx/m}]",
            "duplicate public model name",
        ),
        (
            "models: [{id: m, api_base: https://example.org/messages, api_key: test-private-key}, {id: openlynx/m}]",
            "duplicate public model name",
        ),
        (
            "models: [{id: m, unknown: test-private-key}]",
            "configuration",
        ),
    ] {
        let error = load(yaml)
            .err()
            .expect("configuration must fail")
            .to_string();
        assert!(error.contains(expected), "{error}");
        assert!(!error.contains("test-private-key"));
    }
}

#[test]
fn explicit_upstream_urls_reject_credentials_fragments_and_incomplete_paths() {
    for url in [
        "ftp://example.test/messages",
        "https://user:private@example.test/messages",
        "https:///messages",
        "https://example.test/v1",
        "https://example.test/messages#private",
        "https://example.test/xresponses",
        "https://example.test:0/messages",
        "https://example.test/v1beta/models/:generateContent",
        "https://example.test/v1beta/models/m%2Fnext:generateContent",
        "https://example.test/v1beta/models/m:streamGenerateContent",
        "https://example.test/v1beta/models/m:generateContent?%61lt=sse",
    ] {
        let err = openlynx_llm::config::EndpointPath::split_url(url)
            .err()
            .expect("invalid URL");
        assert!(!err.to_string().contains("private"));
    }
}

#[test]
fn gemini_catalog_uses_a_valid_backend_name_and_custom_urls_pin_the_target() {
    for name in ["..", "org/model", "m%2Fnext", "m?alt=sse"] {
        let id = format!("google/{name}");
        let config = Config::from_model(id, None, |_| Some("upstream-key".into())).unwrap();
        assert!(
            config.compile(|| Ok("client-key".into())).is_err(),
            "{name}"
        );
    }
    let yaml = "models: [{id: openlynx/team/alias, api_base: 'https://example.test/models/fixed:generateContent', api_key: key}]";
    assert!(load(yaml).is_ok());
    for template in ["{model}", "%7Bmodel%7D"] {
        let err = load(&yaml.replace("models/fixed:", &format!("models/{template}:")))
            .err()
            .unwrap();
        assert!(err.to_string().contains("upstream model"));
    }
}

#[test]
fn structural_errors_locate_the_field_without_quoting_secrets() {
    for (yaml, path, reason) in [
        (
            "providers: [{id: deepseek}]\nmodels: []",
            "providers[0]",
            "missing field `api_key`",
        ),
        (
            "models: [{id: m, api_kee: top-secret}]",
            "models[0]",
            "unknown field",
        ),
        (
            "models: []\nkeys: top-secret",
            "keys",
            "unexpected value type",
        ),
    ] {
        let error = Config::from_yaml(yaml).err().unwrap().to_string();
        assert!(error.contains(path) && error.contains(reason), "{error}");
        assert!(!error.contains("top-secret"));
    }
}

#[test]
fn explicit_client_keys_are_all_validated_without_accessing_the_default_file() {
    let config = format!("{CUSTOM}\nkeys: [{{id: one, key: first}}, {{id: two, key: second}}]");
    let compiled = load(&config).unwrap();
    for key in ["first", "second"] {
        assert!(compiled.keys.authenticate(key).is_ok());
    }
    assert!(compiled.keys.authenticate("test-local-default").is_err());
    for keys in [
        "[{id: one, key: ''}]",
        "[{id: one, key: env.MISSING}]",
        "[{id: one, key: a}, {id: one, key: b}]",
        "[{id: one, key: a}, {id: two, key: a}]",
        "null",
    ] {
        assert!(
            load(&format!("{CUSTOM}\nkeys: {keys}")).is_err(),
            "accepted {keys}"
        );
    }
}

#[test]
fn quick_models_compile_to_the_same_gateway_as_yaml() {
    let endpoint = "https://custom.example/v1/messages?version=2";
    for (id, api_base, expected_env, config) in [
        ("deepseek/team/future", None, "DEEPSEEK_API_KEY",
            "providers: [{id: deepseek, api_key: upstream-key}]\nmodels: [{id: deepseek/team/future}]".to_owned()),
        ("openlynx/team/future", Some(endpoint), "OPENLYNX_API_KEY",
            format!("models: [{{id: openlynx/team/future, api_base: '{endpoint}', api_key: upstream-key}}]")),
        ("plain", Some(endpoint), "OPENLYNX_API_KEY",
            format!("models: [{{id: plain, api_base: '{endpoint}', api_key: upstream-key}}]")),
    ] {
        let quick = Config::from_model(id.into(), api_base.map(str::to_owned), |name| {
            assert_eq!(name, expected_env);
            Some("upstream-key".into())
        }).unwrap().compile(|| Ok("test-local-default".into())).unwrap();
        let file = load(&config).unwrap();
        assert_eq!(serde_json::to_value(&quick.llm).unwrap(), serde_json::to_value(&file.llm).unwrap());
        assert!(quick.llm_policies.require_client_key);
        assert!(quick.keys.authenticate("test-local-default").is_ok());
        assert!(quick.keys.authenticate("upstream-key").is_err());
    }
}

#[test]
fn quick_model_errors_reject_invalid_sources_and_never_substitute_a_different_key() {
    for (id, api_base, expected) in [
        ("model", None, "--api-base"),
        ("openlynx/model", None, "--api-base"),
        (
            "deepseek/model",
            Some("https://another.example/messages"),
            "--api-base",
        ),
        (
            "other/model",
            Some("https://other.example/messages"),
            "unknown",
        ),
        ("deepseek/", None, "invalid model ID"),
        ("/model", None, "invalid model ID"),
    ] {
        let err = Config::from_model(id.into(), api_base.map(str::to_owned), |_| {
            panic!("invalid input should not look up credentials")
        })
        .err()
        .unwrap();
        assert!(err.to_string().contains(expected), "{err}");
    }
    for value in [None, Some(String::new())] {
        let err = Config::from_model("deepseek/m".into(), None, |name| {
            if name == "DEEPSEEK_API_KEY" {
                value
            } else {
                Some("unrelated-secret".into())
            }
        })
        .err()
        .unwrap();
        assert!(err.to_string().contains("DEEPSEEK_API_KEY"));
        assert!(!err.to_string().contains("unrelated-secret"));
    }
    let err = Config::from_model(
        "m".into(),
        Some("https://example.org/messages".into()),
        |_| None,
    )
    .err()
    .unwrap();
    assert!(err.to_string().contains("OPENLYNX_API_KEY"));
}

#[test]
fn builtin_models_use_the_catalog_key_and_keep_workloads_independent() {
    use openlynx_llm::Workload::{Chat, Embedding};
    for provider in openlynx_provider::PROVIDERS {
        let variable = provider.key_env.expect("built-in provider key_env");
        let has_embeddings = provider
            .endpoints
            .iter()
            .any(|e| e.api == openlynx_provider::Api::Embeddings);
        let workloads = if has_embeddings {
            &[Chat, Embedding][..]
        } else {
            &[Chat][..]
        };
        let id = format!("{}/future-model", provider.id);
        let config = Config::from_model(id.clone(), None, |name| {
            assert_eq!(name, variable);
            Some("vendor-secret".into())
        })
        .unwrap()
        .compile(|| Ok("client-key".into()))
        .unwrap();
        let (_, public) = id.split_once('/').unwrap();
        let model = &config.llm.models[public];
        assert_eq!(model.workloads, workloads);
        assert_eq!(model.backends[0].upstream_model, public);
    }
}

fn stored_gateway() -> StoredConfig {
    StoredConfig {
        keys: [("first".into(), "client-key".into())].into(),
        ..Default::default()
    }
}

#[test]
fn catalog_suggestions_fit_the_configured_provider_and_console_resource_id() {
    let mut cases: Vec<(&str, String, bool)> = Vec::new();
    if openlynx_provider::find("google").is_some() {
        cases.extend([
            ("google", "gemini-2.5-flash".into(), true),
            ("google", "models/gemini-2.5-flash".into(), true),
            ("google", "team/gemini".into(), false),
            ("google", "models/models/gemini".into(), false),
        ]);
    }
    let other = openlynx_provider::PROVIDERS
        .iter()
        .copied()
        .find(|p| p.id != "google")
        .unwrap_or(openlynx_provider::PROVIDERS[0]);
    let remaining = 2048 - (other.id.len() + 1);
    let exact_limit = format!(
        "{}{}",
        "界".repeat(remaining / 3),
        "a".repeat(remaining % 3)
    );
    let over_limit = format!("{exact_limit}x");
    cases.extend([
        (other.id, "~team/内测 v1:free".into(), true),
        (other.id, exact_limit, true),
        (other.id, over_limit, false),
    ]);
    for (provider, model, expected) in cases {
        assert_eq!(
            accepts_catalog_model(provider, &model),
            expected,
            "{provider}/{model}"
        );
        let mut stored = stored_gateway();
        stored.providers.push(Provider {
            id: provider.into(),
            name: None,
            api_key: "upstream-key".into(),
            api_base: None,
            auth: None,
        });
        stored.models.push(Model {
            id: format!("{provider}/{model}"),
            alias: None,
            api_base: None,
            api_key: None,
        });
        assert_eq!(stored.compile().is_ok(), expected, "{provider}/{model}");
    }
}

fn assert_console_error(stored: &StoredConfig, reason: &str) {
    let message = stored
        .compile_for_console()
        .err()
        .expect("invalid snapshot");
    assert!(message.contains(reason), "expected {reason}, got {message}");
    assert!(!message.contains("private-marker"));
}

#[test]
fn console_errors_explain_invalid_routes_without_echoing_keys_urls_or_model_names() {
    let mut stored = stored_gateway();
    let custom = Model {
        id: "private-marker".into(),
        alias: None,
        api_base: Some("https://example.test/messages".into()),
        api_key: Some("private-marker".into()),
    };
    stored.models = vec![
        custom.clone(),
        Model {
            id: "openlynx/private-marker".into(),
            ..custom
        },
    ];
    assert_console_error(&stored, "duplicate public model name");
    stored.models.truncate(1);
    for url in [
        "https://user:private-marker@example.test/messages",
        "https://example.test/unsupported?token=private-marker",
    ] {
        stored.models[0].api_base = Some(url.into());
        assert_console_error(&stored, "api_base");
    }
    stored.models[0].api_base = None;
    assert_console_error(&stored, "requires api_base");
    stored.models[0] = Model {
        id: "deepseek/private-marker".into(),
        alias: None,
        api_base: None,
        api_key: None,
    };
    assert_console_error(&stored, "undeclared provider");
    stored.providers.push(Provider {
        id: "private-marker".into(),
        name: None,
        api_key: "private-marker".into(),
        api_base: None,
        auth: None,
    });
    assert_console_error(&stored, "custom provider requires api_base");
}

#[test]
fn stored_ids_fit_in_console_item_paths() {
    let mut stored = stored_gateway();
    stored.keys = [("é".repeat(1024), "client-key".into())].into();
    assert!(stored.compile_for_console().is_ok());
    for id in ["", ".", "..", "bad\u{0085}id", &"é".repeat(1025)] {
        stored.keys = [(id.into(), "client-key".into())].into();
        assert_console_error(&stored, "2048 bytes");
        assert!(stored.compile().is_err());
    }
    stored = stored_gateway();
    stored.providers.push(Provider {
        id: ".".into(),
        name: None,
        api_key: "key".into(),
        api_base: None,
        auth: None,
    });
    assert_console_error(&stored, "2048 bytes");
    stored.providers.clear();
    stored.mcps.push(Mcp {
        id: "..".into(),
        url: "https://example.test/mcp".into(),
        api_key: None,
        allowed_tools: vec!["find".into()],
    });
    assert_console_error(&stored, "2048 bytes");
    stored.mcps.clear();
    stored.models.push(Model {
        id: ".".into(),
        alias: None,
        api_base: Some("https://example.test/messages".into()),
        api_key: Some("key".into()),
    });
    assert_console_error(&stored, "2048 bytes");
    assert!(
        load("models: [{id: '.', api_base: https://example.test/messages, api_key: key}]").is_ok()
    );
}

#[test]
fn stored_empty_gateway_requires_at_least_one_valid_key() {
    let mut stored = stored_gateway();
    let compiled = stored.compile().unwrap();
    assert!(compiled.llm.models.is_empty());
    assert!(compiled.mcp.servers.is_empty());
    assert!(compiled.llm_policies.require_client_key);
    assert_eq!(
        compiled.keys.authenticate("client-key").unwrap().id,
        "local"
    );
    assert!(compiled.keys.authenticate("other").is_err());

    stored.keys.clear();
    assert!(stored.compile().is_err());
    assert_console_error(&stored, "at least one client key");
    stored.keys.insert("  ".into(), "client-key".into());
    assert!(stored.compile().is_err());
    stored.keys = [("first".into(), "".into())].into();
    assert!(stored.compile().is_err());
    stored = stored_gateway();
    stored.keys.insert("second".into(), "client-key".into());
    assert!(stored.compile().is_err());
    assert_console_error(&stored, "duplicate client keys");
}

#[test]
fn stored_routes_use_literal_values_and_share_the_local_identity() {
    let mut stored = stored_gateway();
    stored.providers.push(Provider {
        id: "deepseek".into(),
        name: None,
        api_key: "env.PROVIDER_KEY".into(),
        api_base: None,
        auth: None,
    });
    stored.models.push(Model {
        id: "deepseek/team/model".into(),
        alias: None,
        api_base: None,
        api_key: None,
    });
    stored.mcps.push(Mcp {
        id: "docs".into(),
        url: "https://example.test/mcp".into(),
        api_key: Some("env.MCP_KEY".into()),
        allowed_tools: vec!["env.TOOL".into()],
    });
    let compiled = stored.compile().unwrap();
    let subject = compiled.keys.authenticate("client-key").unwrap().id;
    assert!(
        compiled.llm.models["team/model"]
            .subjects
            .contains(&subject)
    );
    assert_eq!(
        compiled.llm.providers["deepseek"].api_key.as_deref(),
        Some("env.PROVIDER_KEY")
    );
    let service = &compiled.mcp.servers["docs"];
    assert_eq!(service.subjects, [subject]);
    assert_eq!(service.allowed_tools, ["env.TOOL"]);
    assert_eq!(service.bearer_token.as_deref(), Some("env.MCP_KEY"));
    for secret in ["env.MCP_KEY", "env.PROVIDER_KEY"] {
        assert!(compiled.keys.authenticate(secret).is_err());
    }
    stored.mcps[0].url.push_str("?token=private-marker");
    assert_console_error(&stored, "URL");
    stored.mcps.clear();
    stored.providers.clear();
    assert!(stored.compile().is_err());
}

#[test]
fn supplied_personal_keys_are_validated_before_hashing() {
    for invalid in ["", "key with spaces", "key\n", "clé"] {
        assert!(validate_client_key(invalid).is_err());
    }
    assert!(validate_client_key("env.CLIENT_KEY").is_ok());
}

#[test]
fn stored_size_limit_counts_the_entire_serialized_snapshot() {
    let mut stored = stored_gateway();
    stored.providers.push(Provider {
        id: "deepseek".into(),
        name: None,
        api_key: String::new(),
        api_base: None,
        auth: None,
    });
    let overhead = serde_json::to_vec(&stored).unwrap().len();
    stored.providers[0].api_key = "x".repeat(MAX_CONFIG_BYTES - overhead);
    assert!(stored.check_size().is_ok());
    assert!(stored.compile().is_ok());
    stored.keys.insert("additional".into(), "another".into());
    assert!(stored.check_size().is_err());
    assert!(stored.compile().is_err());
    assert_console_error(&stored, "size limit");
}

#[test]
fn model_aliases_separate_public_names_from_upstream_models() {
    let builtin = openlynx_provider::PROVIDERS[0].id;
    let config = load(&format!(
        "providers:
  - {{id: {builtin}, api_key: builtin-key}}
  - {{id: openlynx-7f3a9c2e, name: Custom Lab, api_base: env.ENDPOINT, api_key: lab-key}}
models:
  - {{id: {builtin}/upstream-m1, alias: aliased}}
  - {{id: openlynx-7f3a9c2e/upstream-m1}}
  - {{id: openlynx/upstream-real, alias: my-alias, api_base: env.ENDPOINT, api_key: single-key}}"
    ))
    .unwrap();
    assert_eq!(
        config.llm.models["aliased"].backends[0].upstream_model,
        "upstream-m1"
    );
    assert_eq!(config.llm.models["aliased"].backends[0].provider, builtin);
    assert_eq!(
        config.llm.models["upstream-m1"].backends[0].provider,
        "openlynx-7f3a9c2e"
    );
    assert_eq!(
        config.llm.models["my-alias"].backends[0].upstream_model,
        "upstream-real"
    );
    assert!(
        load(&format!(
            "providers: [{{id: {builtin}, name: Custom, api_base: env.ENDPOINT, api_key: key}}]\nmodels: [{{id: {builtin}/upstream-m1}}]"
        ))
        .is_err()
    );
    assert!(
        load(&format!(
            "providers: [{{id: {builtin}, api_key: k}}]\nmodels: [{{id: {builtin}/a, alias: same}}, {{id: {builtin}/b, alias: same}}]"
        ))
        .is_err()
    );
    for invalid_alias in ["\"\"", "\" padded\"", "\"bad\\nalias\""] {
        assert!(
            load(&format!(
                "providers: [{{id: {builtin}, api_key: k}}]\nmodels: [{{id: {builtin}/a, alias: {invalid_alias}}}]",
            ))
            .is_err()
        );
    }
}
