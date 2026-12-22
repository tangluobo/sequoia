use super::{Profile, SettingsState};
use std::collections::HashMap;
use tokio::{runtime::Runtime, sync::oneshot, task::AbortHandle};
use tomato_services::commands::{Command, CommandHandler, Engine, Output};

#[derive(Default)]
pub(in crate::app) struct Catalogs {
    entries: HashMap<String, Entry>,
}

struct Entry {
    provider: Profile,
    models: Vec<String>,
    error: Option<String>,
    job: Option<Job>,
}

struct Job {
    reply: oneshot::Receiver<anyhow::Result<Vec<String>>>,
    task: AbortHandle,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Catalogs {
    pub(super) fn models(&self, provider: &Profile) -> &[String] {
        self.entries
            .get(&provider.id)
            .filter(|entry| entry.provider.same_api(provider))
            .map_or(&[], |entry| entry.models.as_slice())
    }

    pub(super) fn loading(&self, id: &str) -> bool {
        self.entries
            .get(id)
            .is_some_and(|entry| entry.job.is_some())
    }

    pub(super) fn error(&self, id: &str) -> Option<&str> {
        self.entries.get(id)?.error.as_deref()
    }

    pub(in crate::app) fn discover(
        &mut self,
        preferences: &SettingsState,
        runtime: Option<&Runtime>,
        ctx: &egui::Context,
    ) {
        let Some(runtime) = runtime else { return };
        let profiles = Profile::read_all(preferences);
        self.entries.retain(|id, entry| {
            profiles
                .iter()
                .any(|profile| profile.id == *id && entry.provider.same_api(profile))
        });
        let pending = self
            .entries
            .values()
            .filter(|entry| entry.job.is_some())
            .count();
        let missing: Vec<_> = profiles
            .iter()
            .filter(|profile| !self.entries.contains_key(&profile.id))
            .take(4usize.saturating_sub(pending))
            .collect();
        for profile in missing {
            self.refresh(profile, runtime, ctx);
        }
    }

    pub(super) fn refresh(&mut self, provider: &Profile, runtime: &Runtime, ctx: &egui::Context) {
        let entry = self
            .entries
            .entry(provider.id.clone())
            .or_insert_with(|| Entry {
                provider: provider.clone(),
                models: Vec::new(),
                error: None,
                job: None,
            });
        if !entry.provider.same_api(provider) {
            entry.provider = provider.clone();
            entry.models.clear();
        }
        entry.error = None;
        let settings = provider.settings();
        let (send, reply) = oneshot::channel();
        let ctx = ctx.clone();
        let task = runtime.spawn(async move {
            let result = Engine::default()
                .execute(Command::ListAiModels {
                    settings: Box::new(settings),
                })
                .await
                .and_then(|output| match output {
                    Output::AiModels(models) => Ok(models),
                    _ => anyhow::bail!("模型列表响应类型无效"),
                });
            let _ = send.send(result);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        });
        entry.job = Some(Job {
            reply,
            task: task.abort_handle(),
        });
    }

    pub(in crate::app) fn poll(&mut self) -> bool {
        let mut changed = false;
        for entry in self.entries.values_mut() {
            let Some(job) = &mut entry.job else { continue };
            match job.reply.try_recv() {
                Ok(Ok(models)) => entry.models = models,
                Ok(Err(error)) => entry.error = Some(error.to_string()),
                Err(oneshot::error::TryRecvError::Closed) => {
                    entry.error = Some("模型列表请求已结束".into())
                }
                Err(oneshot::error::TryRecvError::Empty) => continue,
            }
            changed = true;
            entry.job = None;
        }
        changed
    }
}
