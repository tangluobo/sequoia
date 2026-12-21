use super::*;
use ring::hmac;

pub const DEFAULT_MESSAGE_TEMPLATE: &str =
    "Tomato 证书通知\n域名：${domain}\n结果：${result}\n时间：${time}";
#[derive(Clone, Copy)]
pub enum MessageVariable {
    Domain,
    Result,
    Time,
    ExpiresAt,
    Directory,
}

impl MessageVariable {
    pub const ALL: [Self; 5] = [
        Self::Domain,
        Self::Result,
        Self::Time,
        Self::ExpiresAt,
        Self::Directory,
    ];

    pub fn definition(self) -> (&'static str, &'static str) {
        match self {
            Self::Domain => ("domain", "证书域名"),
            Self::Result => ("result", "操作结果"),
            Self::Time => ("time", "通知时间"),
            Self::ExpiresAt => ("expires_at", "证书到期时间"),
            Self::Directory => ("directory", "远程部署目录"),
        }
    }
}

pub fn validate_message_template(template: &str) -> Result<()> {
    render_message(template, |_| String::new()).map(drop)
}

pub(super) fn render_message(
    template: &str,
    value: impl Fn(MessageVariable) -> String,
) -> Result<String> {
    ensure!(template.len() <= 4096, "消息模板过长");
    let mut rest = if template.trim().is_empty() {
        DEFAULT_MESSAGE_TEMPLATE
    } else {
        template
    };
    let mut message = String::new();
    while let Some((literal, variable)) = rest.split_once("${") {
        message.push_str(literal);
        let (name, remaining) = variable
            .split_once('}')
            .context("消息模板的变量缺少右花括号")?;
        let variable = MessageVariable::ALL
            .into_iter()
            .find(|variable| variable.definition().0 == name)
            .context("消息模板包含未支持的变量，请从变量列表中选择")?;
        message.push_str(&value(variable));
        ensure!(message.len() <= 16 * 1024, "替换变量后的消息过长");
        rest = remaining;
    }
    message.push_str(rest);
    ensure!(message.len() <= 16 * 1024, "替换变量后的消息过长");
    Ok(message)
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Webhook(String);

impl std::fmt::Debug for Webhook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Webhook([redacted])")
    }
}

impl Webhook {
    pub fn new(value: &str) -> Result<Self> {
        let webhook = Self(value.trim().to_owned());
        webhook.url()?;
        Ok(webhook)
    }

    pub(super) fn url(&self) -> Result<reqwest::Url> {
        let invalid = || anyhow::anyhow!("请填写有效的 HTTPS Webhook 地址");
        ensure!(self.0.len() <= 2048, "Webhook 地址过长");
        let url = reqwest::Url::parse(&self.0).map_err(|_| invalid())?;
        let loopback = match url.host() {
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            _ => false,
        };
        if url.host().is_none()
            || (url.scheme() != "https" && !(url.scheme() == "http" && loopback))
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(invalid());
        }
        Ok(url)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WebhookProvider {
    Feishu,
    DingTalk,
    WeCom,
    Generic,
}

impl WebhookProvider {
    pub const ALL: [Self; 4] = [Self::Feishu, Self::DingTalk, Self::WeCom, Self::Generic];

    pub fn label(self) -> &'static str {
        match self {
            Self::Feishu => "飞书",
            Self::DingTalk => "钉钉",
            Self::WeCom => "企业微信",
            Self::Generic => "通用 Webhook",
        }
    }

    pub fn supports_signing(self) -> bool {
        matches!(self, Self::Feishu | Self::DingTalk)
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SigningKey(String);

impl std::fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SigningKey([redacted])")
    }
}

impl SigningKey {
    pub fn new(value: &str) -> Result<Self> {
        let key = Self(value.trim().into());
        key.validate()?;
        Ok(key)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            !self.0.is_empty() && self.0.len() <= 1024 && !self.0.chars().any(char::is_control),
            "机器人加签密钥无效"
        );
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub enum SigningChange {
    #[default]
    Keep,
    Remove,
    Replace(SigningKey),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notification {
    pub provider: WebhookProvider,
    pub webhook: Webhook,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing_key: Option<SigningKey>,
}

impl Notification {
    pub fn new(
        provider: WebhookProvider,
        address: &str,
        signing_key: Option<SigningKey>,
    ) -> Result<Self> {
        let notification = Self {
            provider,
            webhook: Webhook::new(address)?,
            signing_key,
        };
        notification.validate()?;
        Ok(notification)
    }

    pub(super) fn validate(&self) -> Result<()> {
        self.webhook.url()?;
        if let Some(key) = &self.signing_key {
            ensure!(
                self.provider.supports_signing(),
                "当前机器人类型无需加签密钥"
            );
            key.validate()?;
        }
        Ok(())
    }

    fn request(&self, text: String, now: chrono::DateTime<Utc>) -> Result<(reqwest::Url, Value)> {
        let mut url = self.webhook.url()?;
        let mut body = match self.provider {
            WebhookProvider::Feishu => json!({"msg_type": "text", "content": {"text": text}}),
            WebhookProvider::DingTalk | WebhookProvider::WeCom => {
                json!({"msgtype": "text", "text": {"content": text}})
            }
            WebhookProvider::Generic => json!({"text": text}),
        };
        if let Some(key) = &self.signing_key {
            match self.provider {
                WebhookProvider::Feishu => {
                    let timestamp = now.timestamp().to_string();
                    body["sign"] =
                        json!(signature(format!("{timestamp}\n{}", key.0).as_bytes(), b""));
                    body["timestamp"] = json!(timestamp);
                }
                WebhookProvider::DingTalk => {
                    let timestamp = now.timestamp_millis().to_string();
                    let sign = signature(
                        key.0.as_bytes(),
                        format!("{timestamp}\n{}", key.0).as_bytes(),
                    );
                    let parameters = url
                        .query_pairs()
                        .filter(|(name, _)| !matches!(name.as_ref(), "timestamp" | "sign"))
                        .map(|(name, value)| (name.into_owned(), value.into_owned()))
                        .collect::<Vec<_>>();
                    url.query_pairs_mut()
                        .clear()
                        .extend_pairs(parameters)
                        .append_pair("timestamp", &timestamp)
                        .append_pair("sign", &sign);
                }
                WebhookProvider::WeCom | WebhookProvider::Generic => {
                    anyhow::bail!("当前机器人类型无需加签密钥")
                }
            }
        }
        Ok((url, body))
    }

    pub(super) async fn send(&self, text: String) -> Result<()> {
        let (url, payload) = self.request(text, Utc::now())?;
        let mut response = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|_| anyhow::anyhow!("无法初始化 Webhook"))?
            .post(url)
            .json(&payload)
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("Webhook 请求失败或超时"))?;
        ensure!(
            response.status().is_success(),
            "Webhook 返回 HTTP {}",
            response.status()
        );
        if self.provider == WebhookProvider::Generic {
            return Ok(());
        }
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| anyhow::anyhow!("无法读取 Webhook 响应"))?
        {
            ensure!(body.len() + chunk.len() <= 16 * 1024, "Webhook 响应过大");
            body.extend_from_slice(&chunk);
        }
        let body: Value =
            serde_json::from_slice(&body).map_err(|_| anyhow::anyhow!("Webhook 响应格式无效"))?;
        let code = match self.provider {
            WebhookProvider::Feishu => body.get("code").or_else(|| body.get("StatusCode")),
            _ => body.get("errcode"),
        }
        .and_then(|code| code.as_i64().or_else(|| code.as_str()?.parse().ok()))
        .context("Webhook 响应缺少结果码")?;
        ensure!(code == 0, "Webhook 返回结果码 {code}");
        Ok(())
    }
}

fn signature(key: &[u8], message: &[u8]) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key);
    base64::engine::general_purpose::STANDARD.encode(hmac::sign(&key, message))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_checks_variables_and_substitutes_values_once() -> Result<()> {
        assert!(validate_message_template("${missing}").is_err());
        assert!(validate_message_template("${time").is_err());
        assert!(validate_message_template(&" ".repeat(4097)).is_err());
        assert_eq!(
            render_message(
                "${domain} · ${time} · ${domain}",
                |variable| match variable {
                    MessageVariable::Domain => "${time}".into(),
                    MessageVariable::Time => "2026-12-17".into(),
                    _ => String::new(),
                }
            )?,
            "${time} · 2026-12-17 · ${time}"
        );
        assert!(render_message("${domain}", |_| "x".repeat(16 * 1024 + 1)).is_err());
        Ok(())
    }

    #[test]
    fn signing_uses_each_platforms_timestamp_and_parameters() -> Result<()> {
        let now = chrono::DateTime::from_timestamp_millis(1_720_000_000_123).unwrap();
        let key = SigningKey::new("fixture-signing-key")?;
        let dingtalk = Notification::new(
            WebhookProvider::DingTalk,
            "http://127.0.0.1/ding?access_token=fixture&timestamp=old&sign=old",
            Some(key.clone()),
        )?;
        let (url, body) = dingtalk.request("部署成功".into(), now)?;
        let parameters = url.query_pairs().collect::<Vec<_>>();
        assert_eq!(parameters.len(), 3);
        assert_eq!(parameters[0], ("access_token".into(), "fixture".into()));
        assert_eq!(parameters[1], ("timestamp".into(), "1720000000123".into()));
        assert_eq!(
            parameters[2],
            (
                "sign".into(),
                "g7A6zpH+AIkqiXW5mcp2MtIYOvCOmSAeoZkgAms4zoI=".into()
            )
        );
        assert_eq!(
            body,
            json!({"msgtype":"text","text":{"content":"部署成功"}})
        );

        let feishu = Notification::new(
            WebhookProvider::Feishu,
            "http://127.0.0.1/feishu",
            Some(key),
        )?;
        let (url, body) = feishu.request("部署成功".into(), now)?;
        assert!(url.query().is_none());
        assert_eq!(body["timestamp"], "1720000000");
        assert_eq!(body["sign"], "qZ/Qy6nBl2X0FHzlESanQLe7u5/Pq66K+HUDzO9TL94=");
        assert!(!format!("{feishu:?}").contains("fixture-signing-key"));
        Ok(())
    }

    #[tokio::test]
    async fn bot_formats_and_success_codes_are_checked_over_loopback() -> Result<()> {
        use axum::{Json, Router, extract::Path, response::IntoResponse, routing::post};
        let (send, mut receive) = tokio::sync::mpsc::channel(8);
        let router = Router::new().route(
            "/{channel}",
            post(
                move |Path(channel): Path<String>, Json(body): Json<Value>| {
                    let send = send.clone();
                    async move {
                        send.send(body).await.unwrap();
                        match channel.as_str() {
                            "feishu" => Json(json!({"StatusCode": 0})).into_response(),
                            "ding" => Json(json!({"errcode": "0"})).into_response(),
                            "wecom" => Json(json!({"errcode": 0})).into_response(),
                            "reject" => Json(json!({"errcode": 93000})).into_response(),
                            _ => reqwest::StatusCode::NO_CONTENT.into_response(),
                        }
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", listener.local_addr()?);
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let text = "证书\nowned.test";
        for (provider, path, payload) in [
            (
                WebhookProvider::Feishu,
                "feishu",
                json!({"msg_type":"text","content":{"text":text}}),
            ),
            (
                WebhookProvider::DingTalk,
                "ding",
                json!({"msgtype":"text","text":{"content":text}}),
            ),
            (
                WebhookProvider::WeCom,
                "wecom",
                json!({"msgtype":"text","text":{"content":text}}),
            ),
            (WebhookProvider::Generic, "generic", json!({"text":text})),
        ] {
            let target = Notification::new(provider, &format!("{base}/{path}"), None)?;
            target.send(text.into()).await?;
            assert_eq!(receive.try_recv()?, payload);
        }
        let rejected = Notification::new(WebhookProvider::WeCom, &format!("{base}/reject"), None)?;
        let error = rejected.send(text.into()).await.unwrap_err();
        assert!(error.to_string().contains("93000"));
        task.abort();
        Ok(())
    }
}
