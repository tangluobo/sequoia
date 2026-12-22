//! Reads the existing global.json names and original encrypted key format.
use super::trim;
use crate::preferences::Preferences;
use anyhow::Context as _;
use serde::Deserialize as _;
use serde_json::Value;
use std::collections::BTreeMap;

const PROFILES: &str = "aiModelProfiles";
const DEFAULT_PROFILE: &str = "aiDefaultModelId";
const IMPORTED_LEGACY_SQL: &str = "aiLegacySqlProfileImported";

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(flatten)]
    options: BTreeMap<String, Value>,
}

impl Profile {
    pub const LIMIT: usize = 32;

    pub fn default_id(preferences: &Preferences) -> &str {
        preferences
            .extra
            .get(DEFAULT_PROFILE)
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    pub fn set_default(preferences: &mut Preferences, id: String) {
        preferences.extra.insert(DEFAULT_PROFILE.into(), id.into());
    }

    pub fn import_legacy_sql(preferences: &mut Preferences) -> anyhow::Result<bool> {
        if preferences
            .extra
            .get(IMPORTED_LEGACY_SQL)
            .and_then(Value::as_bool)
            == Some(true)
        {
            return Ok(false);
        }
        let legacy = Settings::read(preferences);
        if !legacy.configured() {
            return Ok(false);
        }
        let existing = Self::read_all(preferences)
            .into_iter()
            .find(|profile| profile.settings() == legacy);
        let id = if let Some(profile) = existing {
            profile.id
        } else {
            let profiles = preferences
                .extra
                .entry(PROFILES.into())
                .or_insert_with(|| Value::Array(Vec::new()))
                .as_array_mut()
                .context("现有模型列表格式有误")?;
            if profiles.len() >= Self::LIMIT {
                return Ok(false);
            }
            let profile = Self::new(format!("AI SQL · {}", legacy.model), &legacy);
            profiles.push(serde_json::to_value(&profile)?);
            profile.id
        };
        if Self::default_id(preferences).is_empty() {
            Self::set_default(preferences, id);
        }
        preferences
            .extra
            .insert(IMPORTED_LEGACY_SQL.into(), true.into());
        Ok(true)
    }

    pub fn read_all(preferences: &Preferences) -> Vec<Self> {
        preferences
            .extra
            .get(PROFILES)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(Self::LIMIT)
            .filter_map(|value| Self::deserialize(value).ok())
            .collect()
    }

    pub fn settings(&self) -> Settings {
        Settings::read_options(&self.options)
    }

    pub fn model(&self) -> &str {
        self.options
            .get("aiModel")
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    pub fn same_api(&self, other: &Self) -> bool {
        ["aiApiBaseUrl", "aiApiKey"]
            .into_iter()
            .all(|key| self.options.get(key) == other.options.get(key))
    }

    pub fn with_settings(mut self, settings: &Settings) -> Self {
        settings.store_options(&mut self.options);
        self
    }

    pub fn new(name: String, settings: &Settings) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            options: BTreeMap::new(),
        }
        .with_settings(settings)
    }

    pub fn store_all(profiles: &[Self], preferences: &mut Preferences) -> anyhow::Result<()> {
        preferences
            .extra
            .insert(PROFILES.into(), serde_json::to_value(profiles)?);
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    pub base: String,
    pub model: String,
    pub key: String,
    pub include_schema: bool,
    pub timeout: u64,
}
impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("configured", &self.configured())
            .field("include_schema", &self.include_schema)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}
impl Settings {
    pub fn read(preferences: &Preferences) -> Self {
        Self::read_options(&preferences.extra)
    }

    fn read_options(options: &BTreeMap<String, Value>) -> Self {
        let text = |name: &str, default: &str| {
            options
                .get(name)
                .map_or(default, |value| value.as_str().unwrap_or_default())
                .to_owned()
        };
        let stored = text("aiApiKey", "");
        let key = if super::blank(&stored) {
            String::new()
        } else if let Some(encrypted) = stored.strip_prefix("TOMATO_ENCRYPTED:") {
            crate::legacy::decrypt(encrypted).unwrap_or_default()
        } else {
            stored
        };
        let timeout = options
            .get("aiRequestTimeoutSeconds")
            .and_then(serde_json::Value::as_i64)
            .filter(|value| *value > 0)
            .unwrap_or(60) as u64;
        Self {
            base: trim(&text("aiApiBaseUrl", "https://api.openai.com/v1")).into(),
            model: trim(&text("aiModel", "")).into(),
            key,
            include_schema: options
                .get("aiIncludeSchema")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true),
            timeout,
        }
    }
    pub fn configured(&self) -> bool {
        !super::blank(&self.base) && !super::blank(&self.model)
    }
    pub fn store(&self, preferences: &mut Preferences) {
        self.store_options(&mut preferences.extra);
    }

    fn store_options(&self, options: &mut BTreeMap<String, Value>) {
        for (name, value) in [
            ("aiApiBaseUrl", trim(&self.base)),
            ("aiModel", trim(&self.model)),
            ("aiApiKey", trim(&self.key)),
        ] {
            options.insert(
                name.into(),
                serde_json::Value::String(if name == "aiApiKey" && !value.is_empty() {
                    format!(
                        "TOMATO_ENCRYPTED:{}",
                        crate::legacy::encrypt_text(value.as_bytes())
                    )
                } else {
                    value.into()
                }),
            );
        }
        options.insert("aiIncludeSchema".into(), self.include_schema.into());
        options.insert(
            "aiRequestTimeoutSeconds".into(),
            self.timeout.clamp(5, 300).into(),
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports_legacy_model_once_and_preserves_the_existing_default() -> anyhow::Result<()> {
        let mut preferences = Preferences::default();
        let mut settings = Settings::read(&preferences);
        settings.model = "previous-sql-model".into();
        settings.timeout = 25;
        settings.include_schema = false;
        settings.store(&mut preferences);

        let mut alternative = settings.clone();
        alternative.model = "global-default".into();
        let default = Profile::new("Existing model".into(), &alternative);
        Profile::set_default(&mut preferences, default.id.clone());
        Profile::store_all(std::slice::from_ref(&default), &mut preferences)?;

        assert!(Profile::import_legacy_sql(&mut preferences)?);
        assert_eq!(Profile::default_id(&preferences), default.id);
        let profiles = Profile::read_all(&preferences);
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[1].settings(), settings);
        assert!(!Profile::import_legacy_sql(&mut preferences)?);
        Profile::store_all(std::slice::from_ref(&default), &mut preferences)?;
        assert!(!Profile::import_legacy_sql(&mut preferences)?);
        assert_eq!(Profile::read_all(&preferences).len(), 1);
        assert_eq!(Settings::read(&preferences), settings);
        Ok(())
    }
    #[test]
    fn model_profiles_preserve_legacy_settings_and_store_encrypted_keys() -> anyhow::Result<()> {
        let mut preferences = Preferences::default();
        let mut legacy = Settings::read(&preferences);
        legacy.model = "legacy-model".into();
        legacy.store(&mut preferences);
        let mut model = legacy.clone();
        model.model = "fixture-model".into();
        model.key = "fixture-model-credential".into();
        let first = Profile::new("fixture".into(), &model);
        Profile::store_all(std::slice::from_ref(&first), &mut preferences)?;
        let encoded = serde_json::to_string(&preferences)?;
        assert!(!encoded.contains(&model.key));
        assert!(encoded.contains("TOMATO_ENCRYPTED:"));
        let restored = Profile::read_all(&serde_json::from_str(&encoded)?);
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].id, first.id);
        assert_eq!(restored[0].settings().key, model.key);
        assert_eq!(Settings::read(&preferences).model, legacy.model);
        Ok(())
    }
    fn assert_original(settings: &Settings, expected: &serde_json::Value) {
        assert_eq!(settings.base, expected["base"].as_str().unwrap());
        assert_eq!(settings.model, expected["model"].as_str().unwrap());
        assert_eq!(settings.key, expected["key"].as_str().unwrap());
        assert_eq!(settings.timeout, expected["timeout"].as_u64().unwrap());
        assert_eq!(
            settings.include_schema,
            expected["includeSchema"].as_bool().unwrap()
        );
        assert_eq!(
            settings.configured(),
            expected["configured"].as_bool().unwrap()
        );
    }
    #[test]
    fn old_global_settings_and_encrypted_keys_match_actual_java() -> anyhow::Result<()> {
        let source: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/sql-ai/original-settings.json"
        ))?;
        for case in source["loads"].as_array().unwrap() {
            let preferences = serde_json::from_value(case["input"].clone())?;
            assert_original(&Settings::read(&preferences), &case["output"]);
        }
        for case in source["saves"].as_array().unwrap() {
            let expected = &case["output"];
            let settings = Settings {
                base: " http://fixture.invalid/v1 ".into(),
                model: " fixture ".into(),
                key: case["key"].as_str().unwrap_or_default().into(),
                include_schema: false,
                timeout: case["timeout"].as_i64().unwrap().max(0) as u64,
            };
            let mut preferences = Preferences::default();
            preferences
                .extra
                .insert("future".into(), serde_json::json!({"preserve":42}));
            settings.store(&mut preferences);
            assert_eq!(preferences.extra["aiApiKey"], case["storedKey"]);
            assert_eq!(preferences.extra["future"]["preserve"], 42);
            assert_original(&Settings::read(&preferences), expected);
        }
        Ok(())
    }
}
