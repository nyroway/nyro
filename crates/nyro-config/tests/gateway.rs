use nyro_config::gateway::Config;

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

fn load(yaml: &str) -> anyhow::Result<nyro_config::compile::Compiled> {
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
    assert_eq!(provider.kind, nyro_llm::config::ProviderKind::Anthropic);
    assert_eq!(provider.base_url, "http://localhost:4321");
    assert_eq!(
        String::from(provider.endpoints[0].clone()),
        "/prefix/messages?version=2"
    );
    assert!(config.keys.authenticate("test-upstream").is_err());
    assert!(config.keys.authenticate("test-local-default").is_ok());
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
            "unknown built-in provider",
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
        let err = nyro_llm::config::EndpointPath::split_url(url)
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
    use nyro_llm::Workload::{Chat, Embedding};
    for (id, variable, workloads) in [
        ("openai/future", "OPENAI_API_KEY", &[Chat, Embedding][..]),
        ("anthropic/new-claude", "ANTHROPIC_API_KEY", &[Chat][..]),
        (
            "google/new-gemini",
            "GOOGLE_API_KEY",
            &[Chat, Embedding][..],
        ),
        (
            "openrouter/acme/new-model",
            "OPENROUTER_API_KEY",
            &[Chat, Embedding][..],
        ),
    ] {
        let config = Config::from_model(id.into(), None, |name| {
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
