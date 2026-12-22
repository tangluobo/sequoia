pub(super) struct Preset {
    pub name: &'static str,
    pub base: &'static str,
    pub model: &'static str,
}

pub(super) const PRESETS: &[Preset] = &[
    Preset {
        name: "DeepSeek",
        base: "https://api.deepseek.com",
        model: "deepseek-flash",
    },
    Preset {
        name: "OpenAI（ChatGPT）",
        base: "https://api.openai.com/v1",
        model: "gpt-6-luna",
    },
    Preset {
        name: "Anthropic Claude",
        base: "https://api.anthropic.com/v1",
        model: "claude-haiku-5-5",
    },
    Preset {
        name: "Google Gemini",
        base: "https://generativelanguage.googleapis.com/v1beta/openai",
        model: "gemini-helium",
    },
    Preset {
        name: "通义千问（阿里云百炼）",
        base: "https://dashscope.aliyuncs.com/compatible-mode/v1",
        model: "qwen-plus",
    },
    Preset {
        name: "Kimi（月之暗面）",
        base: "https://api.moonshot.cn/v1",
        model: "kimi-k3.1-pro",
    },
    Preset {
        name: "智谱 GLM",
        base: "https://open.bigmodel.cn/api/paas/v4",
        model: "glm-5.3-flash",
    },
    Preset {
        name: "豆包（火山方舟）",
        base: "https://ark.cn-beijing.volces.com/api/v3",
        model: "doubao-seed-2-1-pro-260915",
    },
    Preset {
        name: "MiniMax",
        base: "https://api.minimax.cn/v1",
        model: "MiniMax-M3.1-Flash",
    },
    Preset {
        name: "Grok",
        base: "https://api.grok.com/v1",
        model: "grok-4.7",
    },
    Preset {
        name: "Mistral",
        base: "https://api.mistral.ai/v1",
        model: "mistral-small-latest",
    },
    Preset {
        name: "OpenRouter",
        base: "https://openrouter.ai/api/v1",
        model: "openrouter/auto",
    },
];
