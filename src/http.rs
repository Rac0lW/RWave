use crate::config::Secret;
use anyhow::{Context, Result, bail};
use reqwest::blocking::{Client, RequestBuilder};
use std::time::Duration;

pub struct Api {
    client: Client,
    base_url: String,
    key: Option<Secret>,
}

impl Api {
    pub fn new(base_url: &str, key: Option<Secret>, timeout: Duration) -> Result<Self> {
        let base_url = base_url.trim_end_matches('/').to_owned();
        if key.is_none() && base_url.starts_with("https://api.openai.com/") {
            bail!("no API key found for {base_url}");
        }
        Ok(Self {
            client: Client::builder()
                .timeout(timeout)
                .user_agent(concat!("rwasr/", env!("CARGO_PKG_VERSION")))
                .build()?,
            base_url,
            key,
        })
    }

    fn authorized(&self, request: RequestBuilder) -> RequestBuilder {
        match &self.key {
            Some(key) => request.bearer_auth(&key.0),
            None => request,
        }
    }

    pub fn get(&self, path: &str) -> RequestBuilder {
        self.authorized(self.client.get(format!("{}{path}", self.base_url)))
    }

    pub fn post(&self, path: &str) -> RequestBuilder {
        self.authorized(self.client.post(format!("{}{path}", self.base_url)))
    }
}

/// Sends the request and returns the body, turning an HTTP error status into an error that quotes
/// the start of the server's reply.
pub fn send(request: RequestBuilder) -> Result<String> {
    let response = request.send().map_err(readable)?;
    let status = response.status();
    let body = response.text().map_err(readable)?;
    if !status.is_success() {
        let excerpt: String = body.trim().chars().take(300).collect();
        bail!("server returned {status}: {excerpt}");
    }
    Ok(body)
}

fn readable(e: reqwest::Error) -> anyhow::Error {
    if e.is_timeout() {
        return anyhow::Error::new(e).context("request timed out");
    }
    anyhow::Error::new(e)
}

pub fn parse<T: serde::de::DeserializeOwned>(body: &str) -> Result<T> {
    serde_json::from_str(body).with_context(|| {
        let excerpt: String = body.trim().chars().take(120).collect();
        format!("unexpected reply from server: {excerpt}")
    })
}
