use crate::Connection;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fmt};

pub const KEY: &str = "tomatoSshEnvironment";
pub const MAX_VARIABLES: usize = 32;
pub const MAX_NAME_BYTES: usize = 128;
pub const MAX_VALUE_BYTES: usize = 8192;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Environment {
    pub enabled: bool,
    pub variables: Vec<Variable>,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Variable {
    pub name: String,
    pub value: String,
}

impl fmt::Debug for Variable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Variable")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl Environment {
    pub fn from_connection(connection: &Connection) -> Self {
        connection
            .options
            .get(KEY)
            .and_then(|value| serde_json::from_value(value.clone()).ok())
            .unwrap_or_default()
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.variables.len() <= MAX_VARIABLES,
            "最多可配置 {MAX_VARIABLES} 个环境变量"
        );
        let mut names = BTreeSet::new();
        let mut value_bytes = 0;
        for (index, variable) in self.variables.iter().enumerate() {
            if !self.enabled && variable.name.is_empty() && variable.value.is_empty() {
                continue;
            }
            let mut bytes = variable.name.bytes();
            ensure!(
                variable.name.len() <= MAX_NAME_BYTES
                    && bytes
                        .next()
                        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
                    && bytes.all(|c| c.is_ascii_alphanumeric() || c == b'_'),
                "第 {} 个环境变量的名称无效，请使用字母、数字和下划线，且不要以数字开头",
                index + 1
            );
            ensure!(
                names.insert(&variable.name),
                "第 {} 个环境变量的名称重复",
                index + 1
            );
            ensure!(
                !variable.value.contains('\0'),
                "第 {} 个环境变量包含无效字符",
                index + 1
            );
            value_bytes += variable.value.len();
        }
        ensure!(
            value_bytes <= MAX_VALUE_BYTES,
            "环境变量的值合计不能超过 8 KiB"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_names_and_removes_environment_data_from_redacted_exports() -> Result<()> {
        let mut config = Environment {
            enabled: true,
            variables: vec![Variable {
                name: "SESSION_TOKEN".into(),
                value: "fixture-value".into(),
            }],
        };
        let mut connection = Connection::new("SSH");
        connection.set(KEY, serde_json::json!(config));
        assert_eq!(connection.redacted().options[KEY], serde_json::Value::Null);
        assert_eq!(Environment::from_connection(&connection), config);
        assert!(!format!("{:?}", config.variables).contains("fixture-value"));
        config.validate()?;
        config.variables.push(config.variables[0].clone());
        assert!(config.validate().is_err());
        config.variables[1].name = "missing[$(command)]".into();
        assert!(config.validate().is_err());
        Ok(())
    }
}
