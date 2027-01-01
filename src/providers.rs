//! Well-known OpenAI-compatible services. Their usual environment variables are the only foreign
//! credentials rwave looks at, and each one is only ever sent to the hosts of its own service.
use crate::config::{Secret, mask};
use reqwest::Url;

#[derive(Debug, PartialEq, Eq)]
pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    pub env: &'static str,
    pub hosts: &'static [&'static str],
    pub base_url: &'static str,
    pub model: &'static str,
}

pub static PROVIDERS: [Provider; 8] = [
    Provider {
        id: "deepseek",
        name: "DeepSeek",
        env: "DEEPSEEK_API_KEY",
        hosts: &["api.deepseek.com"],
        base_url: "https://api.deepseek.com/v1",
        model: "deepseek-chat",
    },
    Provider {
        id: "openai",
        name: "OpenAI",
        env: "OPENAI_API_KEY",
        hosts: &["api.openai.com"],
        base_url: "https://api.openai.com/v1",
        model: "gpt-4o-mini",
    },
    Provider {
        id: "dashscope",
        name: "Qwen / DashScope",
        env: "DASHSCOPE_API_KEY",
        hosts: &["dashscope.aliyuncs.com", "dashscope-intl.aliyuncs.com"],
        base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
        model: "qwen-turbo",
    },
    Provider {
        id: "moonshot",
        name: "Moonshot / Kimi",
        env: "MOONSHOT_API_KEY",
        hosts: &["api.moonshot.cn", "api.moonshot.ai"],
        base_url: "https://api.moonshot.cn/v1",
        model: "moonshot-v1-8k",
    },
    Provider {
        id: "siliconflow",
        name: "SiliconFlow",
        env: "SILICONFLOW_API_KEY",
        hosts: &["api.siliconflow.cn", "api.siliconflow.com"],
        base_url: "https://api.siliconflow.cn/v1",
        model: "Qwen/Qwen2.5-7B-Instruct",
    },
    Provider {
        id: "openrouter",
        name: "OpenRouter",
        env: "OPENROUTER_API_KEY",
        hosts: &["openrouter.ai"],
        base_url: "https://openrouter.ai/api/v1",
        model: "openai/gpt-4o-mini",
    },
    Provider {
        id: "groq",
        name: "Groq",
        env: "GROQ_API_KEY",
        hosts: &["api.groq.com"],
        base_url: "https://api.groq.com/openai/v1",
        model: "llama-3.3-70b-versatile",
    },
    Provider {
        id: "gemini",
        name: "Google Gemini",
        env: "GEMINI_API_KEY",
        hosts: &["generativelanguage.googleapis.com"],
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        model: "gemini-2.5-flash",
    },
];

impl Provider {
    /// The key in this provider's variable, unless it is blank.
    pub fn key(&self, env: impl Fn(&str) -> Option<String>) -> Option<Secret> {
        let value = env(self.env)?;
        let value = value.trim();
        (!value.is_empty()).then(|| Secret(value.to_owned()))
    }
}

pub struct Detected {
    pub provider: &'static Provider,
    /// The masked key.
    pub preview: String,
}

impl std::fmt::Display for Detected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}, {}", self.provider.env, self.preview)
    }
}

/// Reads only the environment of this process, never files or credentials of other programs.
pub fn detect_in_env() -> Vec<Detected> {
    detect(process_env)
}

pub fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn detect(env: impl Fn(&str) -> Option<String>) -> Vec<Detected> {
    PROVIDERS
        .iter()
        .filter_map(|provider| {
            let preview = mask(&provider.key(&env)?.0);
            Some(Detected { provider, preview })
        })
        .collect()
}

/// The host that requests to `base_url` go to, in lower case. Parsed by the HTTP client's own
/// parser, so tricks like `https://api.openai.com@evil.example` cannot make the two disagree.
pub fn host(base_url: &str) -> Option<String> {
    let url = http_url(base_url)?;
    url.host_str().map(str::to_ascii_lowercase)
}

fn http_url(base_url: &str) -> Option<Url> {
    Url::parse(base_url)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
}

/// The provider that officially serves `base_url`. Unencrypted URLs belong to nobody.
pub fn for_url(base_url: &str) -> Option<&'static Provider> {
    if http_url(base_url)?.scheme() != "https" {
        return None;
    }
    let host = host(base_url)?;
    PROVIDERS.iter().find(|p| p.hosts.contains(&&*host))
}

/// Servers on this machine usually need no key.
pub fn is_local(base_url: &str) -> bool {
    host(base_url).is_some_and(|host| {
        let ip = host.trim_start_matches('[').trim_end_matches(']');
        host == "localhost"
            || ip
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_url_belongs_to_its_provider() {
        for provider in &PROVIDERS {
            assert_eq!(for_url(provider.base_url), Some(provider));
        }
    }

    #[test]
    fn only_official_https_hosts_match() {
        let id = |url| for_url(url).map(|p| p.id);
        assert_eq!(id("https://API.DeepSeek.com:443/v1/"), Some("deepseek"));
        assert_eq!(
            id("https://dashscope-intl.aliyuncs.com/x"),
            Some("dashscope")
        );
        for url in [
            "https://api.openai.com.evil.example/v1",
            "https://api.openai.com@evil.example/v1",
            "https://evil.example/api.openai.com",
            "https://evil.example\\@api.openai.com/v1",
            "https://my-api.openai.com/v1",
            "http://api.openai.com/v1",
            "http://localhost:11434/v1",
            "api.openai.com",
            "",
        ] {
            assert_eq!(id(url), None, "{url}");
        }
    }

    #[test]
    fn detection_skips_blanks_and_masks_keys() {
        let found = detect(|name| match name {
            "GROQ_API_KEY" => Some(" gsk-1234567890abcd\n".into()),
            "OPENAI_API_KEY" => Some("  ".into()),
            _ => None,
        });
        let shown: Vec<_> = found.iter().map(ToString::to_string).collect();
        assert_eq!(shown, ["GROQ_API_KEY, gsk****abcd"]);
    }

    #[test]
    fn local_servers_are_recognized() {
        assert!(is_local("http://localhost:11434/v1") && is_local("http://127.0.0.1/v1"));
        assert!(is_local("http://[::1]:8080/v1"));
        assert!(!is_local("https://api.openai.com/v1") && !is_local("nonsense"));
    }
}
