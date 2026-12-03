//! Offline provider catalog. Model IDs are suggestions, never an allowlist.

pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    pub key_env: Option<&'static str>,
    pub models: &'static [&'static str],
    /// The first endpoint for each workload is the fallback for protocol conversion.
    pub endpoints: &'static [&'static str],
    pub auth: Auth,
}

#[derive(Clone, Copy)]
pub enum Auth {
    /// Use the credential header specified by the selected wire protocol.
    Protocol,
    /// Use Authorization: Bearer for every wire API on this provider.
    Bearer,
}

// Provider metadata and model IDs from anomalyco/models.dev at 7ed01e363f9967f62bf288524d3dafd51eb599cb.
const DEEPSEEK: Provider = Provider {
    id: "deepseek",
    name: "DeepSeek",
    key_env: Some("DEEPSEEK_API_KEY"),
    models: &[
        "deepseek-flash",
        "deepseek-v4-flash",
        "deepseek-v4-flash-vision-exp",
        "deepseek-v4-pro",
    ],
    endpoints: &[
        "https://api.deepseek.com/chat/completions",
        "https://api.deepseek.com/responses",
        "https://api.deepseek.com/anthropic/v1/messages",
    ],
    auth: Auth::Protocol,
};

const OPENAI: Provider = Provider {
    id: "openai",
    name: "OpenAI",
    key_env: Some("OPENAI_API_KEY"),
    models: &[
        "gpt-4.1-mini",
        "gpt-5-mini",
        "text-embedding-3-small",
        "text-embedding-3-large",
    ],
    endpoints: &[
        "https://api.openai.com/v1/responses",
        "https://api.openai.com/v1/chat/completions",
        "https://api.openai.com/v1/embeddings",
    ],
    auth: Auth::Protocol,
};

const ANTHROPIC: Provider = Provider {
    id: "anthropic",
    name: "Anthropic",
    key_env: Some("ANTHROPIC_API_KEY"),
    models: &["claude-sonnet-4-6", "claude-haiku-4-5"],
    endpoints: &[
        "https://api.anthropic.com/v1/messages",
        "https://api.anthropic.com/v1/chat/completions",
    ],
    auth: Auth::Protocol,
};

const GOOGLE: Provider = Provider {
    id: "google",
    name: "Google",
    key_env: Some("GOOGLE_API_KEY"),
    models: &[
        "gemini-2.5-flash",
        "gemini-embedding-001",
        "gemini-embedding-2",
    ],
    endpoints: &[
        "https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent",
        "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
        "https://generativelanguage.googleapis.com/v1beta/openai/embeddings",
    ],
    auth: Auth::Protocol,
};

const OPENROUTER: Provider = Provider {
    id: "openrouter",
    name: "OpenRouter",
    key_env: Some("OPENROUTER_API_KEY"),
    models: &[
        "openai/gpt-4.1-mini",
        "anthropic/claude-sonnet-4.6",
        "openai/text-embedding-3-small",
    ],
    endpoints: &[
        "https://openrouter.ai/api/v1/chat/completions",
        "https://openrouter.ai/api/v1/responses",
        "https://openrouter.ai/api/v1/messages",
        "https://openrouter.ai/api/v1/embeddings",
    ],
    auth: Auth::Bearer,
};

pub fn find(id: &str) -> Option<&'static Provider> {
    match id {
        "deepseek" => Some(&DEEPSEEK),
        "openai" => Some(&OPENAI),
        "anthropic" => Some(&ANTHROPIC),
        "google" => Some(&GOOGLE),
        "openrouter" => Some(&OPENROUTER),
        _ => None,
    }
}
