use anyhow::{Result, ensure};
use reqwest::Url;
use serde::Deserialize;
use std::{collections::BTreeSet, time::Duration};
use tomato_core::ai_sql::{MAX_TEXT, settings::Settings};

#[derive(Deserialize)]
struct Page {
    data: Vec<Model>,
    #[serde(default)]
    has_more: bool,
    last_id: Option<String>,
}

#[derive(Deserialize)]
struct Model {
    id: String,
    input_modalities: Option<Vec<String>>,
    output_modalities: Option<Vec<String>>,
    architecture: Option<Architecture>,
    capabilities: Option<Capabilities>,
}

#[derive(Deserialize)]
struct Architecture {
    input_modalities: Option<Vec<String>>,
    output_modalities: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct Capabilities {
    completion_chat: Option<bool>,
}

impl Model {
    fn supports_text(&self) -> bool {
        let text = |modalities: &Vec<String>| modalities.iter().any(|item| item == "text");
        self.input_modalities.as_ref().is_none_or(text)
            && self.output_modalities.as_ref().is_none_or(text)
            && self.architecture.as_ref().is_none_or(|architecture| {
                architecture.input_modalities.as_ref().is_none_or(text)
                    && architecture.output_modalities.as_ref().is_none_or(text)
            })
            && self
                .capabilities
                .as_ref()
                .and_then(|capabilities| capabilities.completion_chat)
                != Some(false)
    }
}

fn endpoint(base: &str) -> Result<Url> {
    let mut url = Url::parse(base.trim()).map_err(|_| anyhow::anyhow!("服务商接口地址无效"))?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none(),
        "服务商接口地址无效"
    );
    let path = url.path().trim_end_matches('/');
    let path = path.strip_suffix("/chat/completions").unwrap_or(path);
    let path = path.strip_suffix("/models").unwrap_or(path);
    let path = if url.host_str() == Some("api.mistral.ai") && path == "/openai/v1" {
        "/v1"
    } else {
        path
    };
    url.set_path(&format!("{path}/models"));
    url.set_fragment(None);
    Ok(url)
}

pub(crate) async fn list(settings: Settings) -> Result<Vec<String>> {
    let endpoint = endpoint(&settings.base)?;
    let timeout = Duration::from_secs(settings.timeout.clamp(5, 300));
    let client = reqwest::Client::builder()
        .connect_timeout(timeout.min(Duration::from_secs(30)))
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .pool_max_idle_per_host(0)
        .build()?;
    tokio::time::timeout(timeout, list_pages(&client, endpoint, &settings.key))
        .await
        .map_err(|_| anyhow::anyhow!("读取模型列表超时"))?
}

async fn list_pages(client: &reqwest::Client, endpoint: Url, key: &str) -> Result<Vec<String>> {
    let anthropic =
        endpoint.scheme() == "https" && endpoint.host_str() == Some("api.anthropic.com");
    let cursor_parameter = if anthropic { "after_id" } else { "after" };
    let mut cursor = None::<String>;
    let mut models = BTreeSet::new();
    let mut model_bytes = 0;
    for _ in 0..32 {
        let mut url = endpoint.clone();
        if let Some(cursor) = &cursor {
            url.query_pairs_mut().append_pair(cursor_parameter, cursor);
        }
        let mut request = client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json");
        if anthropic {
            request = request
                .header("anthropic-version", "2023-06-01")
                .header("x-api-key", key);
        } else if !key.is_empty() {
            request = request.bearer_auth(key);
        }
        let mut response = request
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("读取模型列表失败或请求超时"))?;
        ensure!(
            response.status().is_success(),
            "服务商模型列表返回 HTTP {}",
            response.status().as_u16()
        );
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| anyhow::anyhow!("读取模型列表失败或请求超时"))?
        {
            ensure!(
                bytes.len().saturating_add(chunk.len()) <= MAX_TEXT,
                "模型列表响应超过 8 MiB"
            );
            bytes.extend_from_slice(&chunk);
        }
        let page: Page = serde_json::from_slice(&bytes)
            .map_err(|_| anyhow::anyhow!("服务商未返回兼容的模型列表"))?;
        for model in page.data {
            if model.id.is_empty()
                || model.id.len() > 256
                || model.id.chars().any(char::is_control)
                || !model.supports_text()
            {
                continue;
            }
            let length = model.id.len();
            if models.insert(model.id) {
                model_bytes += length;
                ensure!(
                    models.len() <= 10_000 && model_bytes <= 512 * 1024,
                    "模型列表过大"
                );
            }
        }
        if !page.has_more {
            ensure!(!models.is_empty(), "服务商未返回可选的文本模型");
            return Ok(models.into_iter().collect());
        }
        ensure!(
            page.last_id
                .as_ref()
                .is_some_and(|next| !next.is_empty() && next.len() <= 256)
                && page.last_id != cursor,
            "服务商模型列表缺少有效的分页位置"
        );
        cursor = page.last_id;
    }
    anyhow::bail!("服务商模型列表分页过多")
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Json, Router,
        http::{HeaderMap, Uri},
        routing::get,
    };

    #[tokio::test]
    async fn discovers_all_pages_with_one_key_and_keeps_text_models() -> Result<()> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let router = Router::new().route("/v1/models", get(|headers: HeaderMap, uri: Uri| async move {
            assert_eq!(headers["authorization"], "Bearer fixture-key");
            Json(if uri.query().is_none() {
                serde_json::json!({
                    "data": [{"id": "flash"}, {"id":"vision-only","output_modalities":["image"]}],
                    "has_more": true,
                    "last_id": "vision-only"
                })
            } else {
                assert_eq!(uri.query(), Some("after=vision-only"));
                serde_json::json!({"data": [
                    {"id": "flash"}, {"id": "reasoner:latest"},
                    {"id": "embed", "capabilities": {"completion_chat": false}}
                ]})
            })
        }));
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        let models = list(Settings {
            base: format!("http://{address}/v1/chat/completions/"),
            model: String::new(),
            key: "fixture-key".into(),
            include_schema: false,
            timeout: 5,
        })
        .await;
        server.abort();
        assert_eq!(models?, ["flash", "reasoner:latest"]);
        Ok(())
    }
}
