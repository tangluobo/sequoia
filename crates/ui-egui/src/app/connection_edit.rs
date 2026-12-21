//! Persistent connection-tree edits publish their candidate only after repository success.
use super::*;
const AUTO_KEYS_LAST_PROFILE: &str = "nativeAutoKeysLastProfile";
pub(super) struct Rename {
    pub id: String,
    pub name: String,
    pub focus: bool,
}
impl TomatoApp {
    pub(super) fn restore_auto_keys(&self, tool: &mut ToolState) {
        if tool.kind != tomato_core::catalog::AUTO_KEYS.0 {
            return;
        }
        if let Some(view) = &mut tool.window_sync
            && let Some(value) = self.settings.extra.get(AUTO_KEYS_LAST_PROFILE)
            && let Ok(options) = serde_json::from_value(value.clone())
        {
            let mut connection = Connection::new("TOOL");
            connection.options = options;
            connection.set("toolType", tomato_core::catalog::AUTO_KEYS.0);
            view.profile = tomato_core::window_sync::Profile::from_connection(&connection);
        }
    }

    pub(super) fn remember_auto_keys(&mut self, tab_id: Option<&str>) {
        let profile = self.tabs.iter().find_map(|tab| {
            if tab_id.is_some_and(|id| tab.id != id) {
                return None;
            }
            if let Panel::Tool(tool) = &tab.panel
                && tool.kind == tomato_core::catalog::AUTO_KEYS.0
                && let Some(view) = &tool.window_sync
                && !view.saved
            {
                return Some(&view.profile);
            }
            None
        });
        let Some(profile) = profile else { return };
        let mut connection = Connection::new("TOOL");
        profile.save(&mut connection);
        let value = serde_json::json!(connection.options);
        if self.settings.extra.get(AUTO_KEYS_LAST_PROFILE) == Some(&value) {
            return;
        }
        if !self.settings.extra.contains_key(AUTO_KEYS_LAST_PROFILE)
            && profile.title.is_empty()
            && profile.role_title.is_empty()
            && profile.background
            && profile.automation.as_deref() == Some(&Default::default())
        {
            return;
        }
        let mut next = self.settings.clone();
        next.extra.insert(AUTO_KEYS_LAST_PROFILE.into(), value);
        match self.preferences.save(&next) {
            Ok(()) => self.settings = next,
            Err(error) => self.error = Some(format!("保存自动按键配置失败：{error:#}")),
        }
    }

    pub(super) fn save_window_automation(&mut self, tab_id: &str, draft: Connection) {
        let mut next = self.store.clone();
        let Some(saved) = next
            .connections
            .iter_mut()
            .find(|c| c.id == draft.id && c.text("toolType") == tomato_core::catalog::AUTO_KEYS.0)
        else {
            self.error = Some("自动按键方案已被删除".into());
            return;
        };
        let profile = tomato_core::window_sync::Profile::from_connection(&draft);
        if let Err(error) = profile.validate(tomato_core::window_sync::Kind::Automation) {
            self.error = Some(error.to_string());
            return;
        }
        profile.save(saved);
        if self.persist_store(next)
            && let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == tab_id)
            && let Panel::Tool(tool) = &mut tab.panel
            && let Some(view) = &mut tool.window_sync
        {
            view.status = "已保存自动按键方案".into();
            view.error = false;
        }
    }
    pub(super) fn rename_connection(&mut self, id: &str) {
        if let Some(c) = self.store.connections.iter().find(|c| c.id == id) {
            self.connection_rename = Some(Rename {
                id: c.id.clone(),
                name: c.name.clone(),
                focus: true,
            });
        }
    }
    pub(super) fn submit_connection_name(&mut self) {
        let Some(rename) = &self.connection_rename else {
            return;
        };
        let name = rename.name.trim().to_owned();
        if name.is_empty() {
            self.error = Some("名称不能为空".into());
            return;
        }
        let mut next = self.store.clone();
        let Some(c) = next.connections.iter_mut().find(|c| c.id == rename.id) else {
            self.error = Some("连接已被删除".into());
            return;
        };
        c.name = name;
        if self.persist_store(next) {
            self.connection_rename = None;
        }
    }
    pub(super) fn copy_connection(&mut self, id: &str) {
        let Some(index) = self.store.connections.iter().position(|c| c.id == id) else {
            return;
        };
        let mut next = self.store.clone();
        let mut copy = next.connections[index].clone();
        copy.id = Connection::new("SSH").id;
        copy.name.push_str(" - 副本");
        next.connections.insert(index + 1, copy);
        self.persist_store(next);
    }
    pub(super) fn new_connection_at(&mut self, parent: Option<String>) {
        self.picker_parent = parent;
        self.picker = Some(0);
    }
    pub(super) fn add_tool_connection(&mut self, connection: Connection) {
        let parent = connection.parent_id.clone();
        let mut next = self.store.clone();
        next.connections.push(connection);
        if let Err(error) = tomato_core::config::validate(&next.connections) {
            self.error = Some(error.to_string());
            return;
        }
        if self.persist_store(next) {
            self.section = 0;
            let mut parent = parent.as_deref();
            while let Some(id) = parent {
                self.collapsed.remove(id);
                parent = self
                    .store
                    .connections
                    .iter()
                    .find(|connection| connection.id == id)
                    .and_then(|connection| connection.parent_id.as_deref());
            }
        }
    }
    pub(super) fn new_folder_at(&mut self, parent: Option<String>) {
        let mut draft = Connection::new("LOCAL_DIRECTORY");
        draft.kind = None;
        draft.name.clear();
        draft.parent_id = parent;
        self.edit_connection(draft);
    }
}
