//! Ordered prompts and replies for an explicitly configured SSH session.
use super::decode_sequence;
use crate::Connection;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

pub const KEY: &str = "tomatoSshLogon";
pub const MAX_STEPS: usize = 32;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    #[default]
    Shell,
    Authentication,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Logon {
    pub enabled: bool,
    pub phase: Phase,
    pub timeout_seconds: u32,
    pub steps: Vec<Step>,
}

impl Default for Logon {
    fn default() -> Self {
        Self {
            enabled: false,
            phase: Phase::Shell,
            timeout_seconds: 30,
            steps: Vec::new(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub expect: String,
    pub send: String,
    pub hidden: bool,
    pub append_return: bool,
}

impl Default for Step {
    fn default() -> Self {
        Self {
            expect: String::new(),
            send: String::new(),
            hidden: false,
            append_return: true,
        }
    }
}

impl Step {
    pub fn reply(&self) -> Result<Vec<u8>> {
        let mut bytes = self.payload()?;
        if self.append_return {
            bytes.push(b'\r');
        }
        ensure!(!bytes.is_empty(), "自动登录步骤需要发送内容或回车");
        Ok(bytes)
    }

    pub fn authentication_reply(&self) -> Result<String> {
        let value = String::from_utf8(self.payload()?)?;
        ensure!(
            !value.contains(['\0', '\r', '\n']),
            "SSH 认证应答不能包含空字节或换行符"
        );
        Ok(value)
    }

    fn payload(&self) -> Result<Vec<u8>> {
        if self.send.is_empty() {
            Ok(Vec::new())
        } else {
            decode_sequence(&self.send)
        }
    }
}

impl Logon {
    pub fn from_connection(connection: &Connection) -> Self {
        connection
            .options
            .get(KEY)
            .and_then(|value| serde_json::from_value::<Self>(value.clone()).ok())
            .filter(|config| config.validate().is_ok())
            .unwrap_or_default()
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=300).contains(&self.timeout_seconds),
            "自动登录等待时间必须在 1–300 秒之间"
        );
        ensure!(
            self.steps.len() <= MAX_STEPS,
            "最多可配置 {MAX_STEPS} 条自动登录步骤"
        );
        if self.enabled {
            ensure!(!self.steps.is_empty(), "请添加至少一条自动登录步骤");
            for (index, step) in self.steps.iter().enumerate() {
                ensure!(
                    !step.expect.is_empty() && step.expect.len() <= 512,
                    "第 {} 条自动登录步骤的等待文字必须为 1–512 字节",
                    index + 1
                );
                match self.phase {
                    Phase::Shell => {
                        step.reply()?;
                    }
                    Phase::Authentication => {
                        step.authentication_reply()?;
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logon_replies_are_removed_from_regular_connection_exports() -> Result<()> {
        let mut connection = Connection::new("SSH");
        let config = Logon {
            enabled: true,
            steps: vec![Step {
                expect: "Password:".into(),
                send: "owned-fixture-password".into(),
                hidden: true,
                append_return: true,
            }],
            ..Default::default()
        };
        connection.set(KEY, serde_json::json!(config));
        assert!(connection.redacted().options[KEY].is_null());
        assert_eq!(
            Logon::from_connection(&connection).steps[0].reply()?,
            b"owned-fixture-password\r"
        );
        Ok(())
    }
}
