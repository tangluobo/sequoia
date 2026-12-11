use super::{table::grid, *};
use crate::tabs::terminal::local_ports::State;
use std::collections::BTreeMap;

pub(in crate::panels::terminal) fn toolbar(
    ui: &mut Ui,
    bar: egui::Rect,
    state: &mut Option<Box<State>>,
    icons: &mut crate::icons::Icons,
) {
    let shown = state.as_ref().is_some_and(|state| state.shown);
    // Tab belongs to the terminal when the user switches workspaces.
    let clicked = tool_button(
        ui,
        bar_center(bar, 0),
        Section::Ports,
        icons,
        shown,
        true,
        ("端口监听", egui::Sense::CLICK),
    );
    if clicked {
        let state = state.get_or_insert_with(Default::default);
        state.shown = !shown;
        if state.shown {
            state.run(ui.ctx(), Vec::new());
        } else {
            state.confirm.clear();
        }
        ui.ctx().request_repaint();
    }
}

pub(in crate::panels::terminal) fn render(
    ui: &mut Ui,
    bounds: egui::Rect,
    state: &mut State,
    icons: &mut crate::icons::Icons,
) {
    state.poll();
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("local-ports")
            .max_rect(bounds),
    );
    child.set_clip_rect(bounds.intersect(ui.clip_rect()));
    child.painter().rect_filled(bounds, 0, Color32::WHITE);
    ports::panel(&mut child, icons, |ui, refresh| {
        if refresh {
            state.run(ui.ctx(), Vec::new());
        }
        if ports::filter(ui, &mut state.tcp, &mut state.udp) {
            state.clear_selection();
        }
        let busy = state.busy();
        let Some(snapshot) = &state.snapshot else {
            return ((), state.notice.clone().unwrap_or_default());
        };
        let visible = ports::visible(&snapshot.table.rows, state.tcp, state.udp);
        let status = state
            .notice
            .clone()
            .unwrap_or_else(|| ports::count(visible.len(), snapshot.table.rows.len()));
        let (_, action) = grid::render(
            ui,
            &snapshot.table,
            grid::State {
                selected: &mut state.selected,
                anchor: &mut state.anchor,
                widths: &mut state.widths,
            },
            &visible,
            busy,
            true,
            Some(&|i| snapshot.targets.get(i).is_some_and(Option::is_some)),
        );
        match action {
            Some("停止") => {
                state.confirm = state
                    .selected
                    .iter()
                    .filter_map(|&i| snapshot.targets.get(i)?.clone())
                    .collect();
            }
            Some("复制端口") => ui.ctx().copy_text(
                state
                    .selected
                    .iter()
                    .filter_map(|&i| snapshot.table.rows.get(i)?.get(2))
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            Some("刷新") => state.run(ui.ctx(), Vec::new()),
            _ => {}
        }
        ((), status)
    });
    confirm(&mut child, state);
}

fn confirm(ui: &mut Ui, state: &mut State) {
    if state.confirm.is_empty() {
        return;
    }
    let owners: BTreeMap<_, _> = state
        .confirm
        .iter()
        .map(|target| {
            let owner = target.owner();
            (owner.pid, owner.name.as_str())
        })
        .collect();
    let modal =
        egui::Modal::new(ui.make_persistent_id("stop-local-listeners")).show(ui.ctx(), |ui| {
            ui.set_width(320.);
            ui.label(RichText::new("确认停止所选进程").strong());
            ui.separator();
            ui.label("确定后将强制终止以下进程。");
            for (pid, name) in owners.iter().take(8) {
                ui.label(format!("{name}（PID {pid}）"));
            }
            if owners.len() > 8 {
                ui.label(format!("另有 {} 个进程", owners.len() - 8));
            }
            ui.horizontal(|ui| {
                let stop = ui.button("停止").clicked();
                let cancel = ui.button("取消").clicked();
                (stop, cancel)
            })
            .inner
        });
    let (stop, cancel) = modal.inner;
    if stop {
        let targets = std::mem::take(&mut state.confirm);
        state.run(ui.ctx(), targets);
    } else if cancel || modal.should_close() {
        state.confirm.clear();
    }
}
