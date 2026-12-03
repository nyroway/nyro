//! Offline provider catalog. Model IDs are suggestions, never an allowlist.

pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    pub key_env: Option<&'static str>,
    pub models: &'static [&'static str],
    /// First endpoint is the default for clients that need protocol conversion.
    pub endpoints: &'static [&'static str],
}

// Provider metadata and model IDs from anomalyco/models.dev at 7ed01e363f9967f62bf288524d3dafd51eb599cb.
// Wire APIs follow the vendor's Chat, Responses and Anthropic API guides at api-docs.deepseek.com.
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
};

pub fn find(id: &str) -> Option<&'static Provider> {
    match id {
        "deepseek" => Some(&DEEPSEEK),
        _ => None,
    }
}
