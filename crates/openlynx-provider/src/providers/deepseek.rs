// Generated from models.dev experimental/v2.0/providers/deepseek.json. Run `make provider ID=deepseek` to refresh.
use crate::{Api, Auth, ModelInfo, ModelType, Provider, ProviderEndpoint};

pub const PROVIDER: Provider = Provider {
    id: "deepseek",
    name: "DeepSeek",
    doc: Some("https://api-docs.deepseek.com/quick_start/pricing"),
    key_env: Some("DEEPSEEK_API_KEY"),
    models: &[
        ModelInfo {
            id: "deepseek-flash",
            r#type: ModelType::Chat,
            apis: &[Api::ChatCompletions, Api::Responses, Api::Messages],
            context: Some(1048576),
            output: Some(393216),
            reasoning: true,
            tools: true,
            vision: true,
        },
        ModelInfo {
            id: "deepseek-v4-pro",
            r#type: ModelType::Chat,
            apis: &[Api::ChatCompletions, Api::Responses, Api::Messages],
            context: Some(1048576),
            output: Some(393216),
            reasoning: true,
            tools: true,
            vision: false,
        },
    ],
    endpoints: &[
        ProviderEndpoint {
            api: Api::ChatCompletions,
            url: "https://api.deepseek.com/chat/completions",
        },
        ProviderEndpoint {
            api: Api::Responses,
            url: "https://api.deepseek.com/responses",
        },
        ProviderEndpoint {
            api: Api::Messages,
            url: "https://api.deepseek.com/anthropic/v1/messages",
        },
    ],
    auth: Auth::Protocol,
};
