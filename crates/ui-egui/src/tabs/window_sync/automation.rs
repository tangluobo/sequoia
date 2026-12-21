use super::State;
use anyhow::{Context, Result, ensure};
use std::collections::{BTreeSet, VecDeque};
use tomato_core::window_sync::automation::{
    Alias, Mode, Role, SLOT_COUNT, Settings, Target, WindowTitle,
};
use tomato_services::window_sync::{AutomationRule, Command, Window};

#[derive(Default)]
pub(crate) struct DesktopAutomation {
    pub(crate) starting: bool,
    pub(crate) aliases: Vec<String>,
    pub(crate) specific: [Option<usize>; SLOT_COUNT],
    pub(crate) window_to_show: usize,
    pub(crate) selected_profile: String,
    pub(crate) log: VecDeque<(String, bool)>,
}

pub(crate) fn title_of(window: &Window) -> WindowTitle {
    WindowTitle {
        title: window.title.clone(),
        game: window.game.clone().unwrap_or_default(),
    }
}

impl State {
    pub(crate) fn automation_settings(&self) -> &Settings {
        self.profile
            .automation
            .as_ref()
            .expect("automatic key settings")
    }

    pub(crate) fn automation_settings_mut(&mut self) -> &mut Settings {
        self.profile.automation.get_or_insert_with(Default::default)
    }

    pub(crate) fn refresh_automation_windows(&mut self) {
        self.desktop.automation.specific.fill(None);
        let windows = &self.desktop.windows;
        self.desktop.automation.aliases = windows
            .iter()
            .map(|window| {
                let key = title_of(window);
                let matches = windows
                    .iter()
                    .filter(|window| title_of(window) == key)
                    .count();
                if matches == 1 {
                    self.automation_settings()
                        .aliases
                        .iter()
                        .find(|alias| alias.window == key)
                        .map(|alias| alias.name.clone())
                        .unwrap_or_default()
                } else {
                    String::new()
                }
            })
            .collect();
        self.desktop.automation.window_to_show = 0;
    }

    pub(crate) fn set_alias(&mut self, index: usize, name: String) {
        let key = title_of(&self.desktop.windows[index]);
        self.desktop.automation.aliases[index].clone_from(&name);
        if self
            .desktop
            .windows
            .iter()
            .filter(|window| title_of(window) == key)
            .count()
            == 1
        {
            let aliases = &mut self.automation_settings_mut().aliases;
            aliases.retain(|alias| alias.window != key);
            if !name.trim().is_empty() {
                aliases.push(Alias {
                    window: key,
                    name: name.trim().into(),
                });
            }
        }
        let selected_target = self
            .role_at(index)
            .map(Target::Role)
            .unwrap_or_else(|| Target::Window(title_of(&self.desktop.windows[index])));
        let selected_slots = self.desktop.automation.specific;
        for (slot, selected) in self
            .automation_settings_mut()
            .slots
            .iter_mut()
            .zip(selected_slots)
        {
            if selected == Some(index) {
                slot.target = selected_target.clone();
            }
        }
    }

    pub(crate) fn role_at(&self, index: usize) -> Option<Role> {
        let window = self.desktop.windows.get(index)?;
        let name = self
            .desktop
            .automation
            .aliases
            .get(index)
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .or(window.role.as_deref())?;
        Some(Role {
            game: window.game.clone().unwrap_or_default(),
            name: name.into(),
        })
    }

    pub(crate) fn roles(&self) -> BTreeSet<Role> {
        (0..self.desktop.windows.len())
            .filter_map(|index| self.role_at(index))
            .chain(
                self.automation_settings()
                    .roles
                    .iter()
                    .map(|row| row.role.clone()),
            )
            .collect()
    }

    fn plan(&self) -> Result<Vec<AutomationRule>> {
        let settings = self.automation_settings();
        let windows = &self.desktop.windows;
        let roles: Vec<_> = (0..windows.len())
            .map(|index| self.role_at(index))
            .collect();
        let mut rules = Vec::new();
        for (index, slot) in settings.slots.iter().enumerate() {
            let checked = self.desktop.targets.iter().copied();
            let targets: Vec<Window> = match settings.mode {
                Mode::Roles => windows
                    .iter()
                    .zip(roles.iter())
                    .zip(checked)
                    .filter(|((_, role), checked)| {
                        *checked
                            && role
                                .as_ref()
                                .is_some_and(|role| settings.slots_for(role)[index])
                    })
                    .map(|((window, _), _)| window.clone())
                    .collect(),
                Mode::Slots if !slot.enabled => continue,
                Mode::Slots => match &slot.target {
                    Target::Checked => windows
                        .iter()
                        .zip(checked)
                        .filter(|(_, checked)| *checked)
                        .map(|(window, _)| window.clone())
                        .collect(),
                    Target::Role(target) => {
                        let matches = windows
                            .iter()
                            .zip(&roles)
                            .filter(|(_, role)| role.as_ref() == Some(target))
                            .map(|(window, _)| window);
                        self.one_window(index, matches)?
                    }
                    Target::Window(target) => self.one_window(
                        index,
                        windows.iter().filter(|window| title_of(window) == *target),
                    )?,
                    Target::LegacyIndex(_) => {
                        anyhow::bail!("请为槽位 {} 重新选择旧方案的目标窗口", index + 1)
                    }
                },
            };
            if targets.is_empty() && settings.mode == Mode::Roles {
                continue;
            }
            ensure!(!targets.is_empty(), "槽位 {} 没有目标窗口", index + 1);
            let (key, every) = slot
                .action()
                .with_context(|| format!("槽位 {}", index + 1))?;
            rules.push(AutomationRule {
                key,
                every,
                targets,
            });
        }
        ensure!(!rules.is_empty(), "请为已打开的目标窗口勾选要执行的按键");
        Ok(rules)
    }

    fn one_window<'a>(
        &self,
        slot: usize,
        mut matches: impl Iterator<Item = &'a Window>,
    ) -> Result<Vec<Window>> {
        if let Some(window) =
            self.desktop.automation.specific[slot].and_then(|index| self.desktop.windows.get(index))
        {
            return Ok(vec![window.clone()]);
        }
        let window = matches
            .next()
            .with_context(|| format!("槽位 {} 的目标窗口未打开，请重新选择", slot + 1))?;
        ensure!(
            matches.next().is_none(),
            "槽位 {} 匹配了多个窗口，请重新选择",
            slot + 1
        );
        Ok(vec![window.clone()])
    }

    pub(crate) fn start_automation(&mut self) {
        match self.plan() {
            Ok(rules) => {
                self.desktop.automation.starting =
                    self.command(Command::StartAutomation(rules, self.profile.background));
            }
            Err(error) => self.notice(format!("{error:#}"), true),
        }
    }

    pub(crate) fn show_automation_window(&mut self) {
        if let Some(window) = self
            .desktop
            .windows
            .get(self.desktop.automation.window_to_show)
            .cloned()
        {
            self.command(Command::ShowWindow(window));
        }
    }

    pub(crate) fn import_automation(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("导入定时按键方案")
            .add_filter("定时按键方案", &["ini"])
            .pick_file()
        {
            self.desktop.searching = self.command(Command::ImportAutomation(path));
        }
    }
}
