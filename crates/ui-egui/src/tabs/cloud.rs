use serde_json::Value;
use tomato_services::{
    backup::Control,
    cloud::{
        Action, Output, Record,
        certificate::{
            Request,
            renewal::{DEFAULT_MESSAGE_TEMPLATE, Deployment, Settings, WebhookProvider},
        },
    },
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    Products,
    Instances(String),
    Domains,
    Records(String),
    Properties,
}
pub struct State {
    pub ddns_path: std::path::PathBuf,
    pub page: Page,
    pub rows: Vec<Value>,
    pub selected: Option<usize>,
    pub detail: String,
    pub loaded: bool,
    pub pending: Option<Action>,
    pub followup: Option<Action>,
    pub status: String,
    pub certificate_refresh: bool,
    pub preserve_certificate_status: bool,
    pub region: String,
    pub record: Option<Record>,
    pub delete: Option<Record>,
    pub certificate: Option<Certificate>,
    pub settings: Option<CertificateSettings>,
    pub control: Option<Control>,
}
pub struct Certificate {
    pub request: Request,
    pub auto_renew: bool,
    pub auto_deploy: bool,
    pub storage_copy: bool,
    pub deployment: Deployment,
    pub notification: NotificationDraft,
    pub tos: bool,
    pub selected_storage: String,
    pub buckets: Vec<String>,
    pub buckets_for: String,
    pub bucket_task: Option<u64>,
    pub bucket_error: Option<String>,
    pub issue_error: Option<String>,
}

pub struct CertificateSettings {
    pub domain: String,
    pub loading: bool,
    pub status: Option<String>,
    pub deployment_error: Option<String>,
    pub can_retry_deployment: bool,
    pub auto_renew: bool,
    pub deploy: bool,
    pub deployment: Deployment,
    pub notification: NotificationDraft,
    pub error: Option<String>,
}

pub struct NotificationDraft {
    pub enabled: bool,
    pub provider: Option<WebhookProvider>,
    pub saved_provider: Option<WebhookProvider>,
    pub saved_signing_key: bool,
    pub address: String,
    pub signing: bool,
    pub signing_key: String,
    pub message_template: String,
}

impl Default for NotificationDraft {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: None,
            saved_provider: None,
            saved_signing_key: false,
            address: String::new(),
            signing: false,
            signing_key: String::new(),
            message_template: DEFAULT_MESSAGE_TEMPLATE.into(),
        }
    }
}

impl CertificateSettings {
    pub fn new(domain: String) -> Self {
        Self {
            domain,
            loading: true,
            status: None,
            deployment_error: None,
            can_retry_deployment: false,
            auto_renew: false,
            deploy: false,
            deployment: Deployment {
                reload_command: "nginx -t && nginx -s reload".into(),
                ..Default::default()
            },
            notification: NotificationDraft::default(),
            error: None,
        }
    }

    pub fn accept(&mut self, settings: Settings) {
        self.status = Some(settings.status);
        self.deployment_error = settings.deployment_error;
        self.can_retry_deployment = settings.can_retry_deployment;
        self.auto_renew = settings.auto_renew;
        self.deploy = settings.deployment.is_some();
        if let Some(deployment) = settings.deployment {
            self.deployment = deployment;
        }
        self.notification = NotificationDraft {
            enabled: settings.has_webhook,
            provider: settings.webhook_provider,
            saved_provider: settings.webhook_provider,
            saved_signing_key: settings.has_signing_key,
            signing: settings.has_signing_key,
            message_template: if settings.message_template.trim().is_empty() {
                DEFAULT_MESSAGE_TEMPLATE.into()
            } else {
                settings.message_template
            },
            ..Default::default()
        };
    }
}

impl State {
    pub fn new() -> Self {
        Self {
            ddns_path: tomato_services::cloud::ddns::path(),
            page: Page::Products,
            rows: Vec::new(),
            selected: None,
            detail: String::new(),
            loaded: false,
            pending: None,
            followup: None,
            status: String::new(),
            certificate_refresh: false,
            preserve_certificate_status: false,
            region: String::new(),
            record: None,
            delete: None,
            certificate: None,
            settings: None,
            control: None,
        }
    }
    pub fn action(&self) -> Option<Action> {
        match &self.page {
            Page::Products => None,
            Page::Instances(_) => Some(Action::Instances {
                region: self.region.clone(),
            }),
            Page::Domains => Some(Action::Domains),
            Page::Records(domain) => Some(Action::Records {
                domain: domain.clone(),
            }),
            Page::Properties => None,
        }
    }
    pub fn accept(&mut self, output: Output) {
        if !std::mem::take(&mut self.preserve_certificate_status) {
            self.status = output.message;
        }
        let change = matches!(
            self.pending.take(),
            Some(Action::SaveRecord { .. } | Action::DeleteRecord { .. } | Action::SetDdns { .. })
        );
        if change {
            self.record = None;
            self.delete = None;
            self.followup = self.action();
        } else {
            self.rows = output.rows;
            self.selected = None;
            self.loaded = true;
        }
    }
    pub fn certificate(&mut self, domain: &str, zone: &str, email: &str) {
        if self.certificate.is_some() || self.settings.is_some() || self.control.is_some() {
            return;
        }
        self.certificate = Some(Certificate {
            request: Request {
                domain: domain.into(),
                dns_zone: zone.into(),
                email: email.into(),
                wildcard: false,
                storage: tomato_core::Connection::new("S3"),
                bucket: String::new(),
                prefix: format!("certificates/{domain}/"),
                server_types: vec![
                    "Nginx".into(),
                    "Apache".into(),
                    "Tomcat (PFX)".into(),
                    "IIS (PFX)".into(),
                    "Java JKS".into(),
                    "通用 PEM".into(),
                ],
                zip_package: true,
                keystore_password: String::new(),
                certificate_authority: "Let's Encrypt（90 天）".into(),
                eab_kid: String::new(),
                eab_hmac: String::new(),
            },
            auto_renew: true,
            auto_deploy: false,
            storage_copy: true,
            deployment: Deployment {
                reload_command: "nginx -t && nginx -s reload".into(),
                ..Default::default()
            },
            notification: NotificationDraft::default(),
            tos: true,
            selected_storage: String::new(),
            buckets: Vec::new(),
            buckets_for: String::new(),
            bucket_task: None,
            bucket_error: None,
            issue_error: None,
        });
    }

    pub fn manage_certificate(&mut self, domain: String) {
        if self.certificate.is_none() && self.settings.is_none() && self.control.is_none() {
            self.settings = Some(CertificateSettings::new(domain));
        }
    }
}
impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}
impl Drop for State {
    fn drop(&mut self) {
        if let Some(c) = &self.control {
            c.cancel();
        }
    }
}
