use super::*;
use crate::panels::terminal::tools::{AI_BUTTON_WIDTH, ai_button};
use crate::theme;
use egui::{Align2, DragAndDrop, PointerButton, Rect, Stroke, StrokeKind, pos2, vec2};
use std::collections::HashMap;

const GAP: f32 = 4.0;
const TITLE_HEIGHT: f32 = 24.0;

struct DraggedTile(String);

fn close_rect(tile: Rect) -> Rect {
    Rect::from_min_size(
        tile.right_top() - vec2(TITLE_HEIGHT, 0.0),
        vec2(TITLE_HEIGHT, TITLE_HEIGHT),
    )
}

impl TomatoApp {
    fn ssh_tile_indices(&mut self) -> Vec<usize> {
        let mut remaining = self
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(index, tab)| {
                super::ssh_commands::ssh_terminal(tab).map(|_| (tab.id.as_str(), index))
            })
            .collect::<HashMap<_, _>>();
        let mut terminals = Vec::with_capacity(remaining.len());
        self.ssh_tile_order.retain(|id| {
            if let Some(index) = remaining.remove(id.as_str()) {
                terminals.push(index);
                true
            } else {
                false
            }
        });
        // Append new sessions in tab order. Moving a tile leaves the ordinary tab order intact.
        if !remaining.is_empty() {
            for tab in &self.tabs {
                if let Some(index) = remaining.remove(tab.id.as_str()) {
                    terminals.push(index);
                    self.ssh_tile_order.push(tab.id.clone());
                }
            }
        }
        terminals
    }

    pub(super) fn ssh_tiles(
        &mut self,
        ui: &mut Ui,
        focus_changed: bool,
        workspace_footer: Option<&str>,
    ) -> bool {
        let terminals = self.ssh_tile_indices();
        let Some(active_index) = terminals
            .iter()
            .position(|&index| self.active.as_ref() == Some(&self.tabs[index].id))
        else {
            return false;
        };

        let columns = ((ui.available_width() / 300.0) as usize)
            .clamp(1, 3)
            .min(terminals.len());
        let rows = terminals.len().div_ceil(columns);
        let height = ((ui.available_height() + GAP) / rows as f32 - GAP).max(180.0);
        let mut scroll = ScrollArea::vertical()
            .id_salt("tiled-ssh-sessions")
            // Wheel input over a terminal belongs to its own scrollback.
            .scroll_source(egui::scroll_area::ScrollSource::SCROLL_BAR)
            .auto_shrink([false, false]);
        if focus_changed {
            scroll =
                scroll.vertical_scroll_offset((active_index / columns) as f32 * (height + GAP));
        }
        let mut intents = Vec::new();
        let mut close = None;
        let mut tab_action = None;
        let mut swap = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = GAP;
            ui.spacing_mut().scroll.floating = false;
            scroll.show_rows(ui, height, rows, |ui, rows| {
                let width = (ui.available_width() - (columns - 1) as f32 * GAP) / columns as f32;
                let mut visible_tiles = Vec::new();
                for row in rows {
                    let (_, bounds) = ui.allocate_space(vec2(ui.available_width(), height));
                    for (column, &index) in
                        terminals[row * columns..].iter().take(columns).enumerate()
                    {
                        let left = bounds.left() + column as f32 * (width + GAP);
                        let rect =
                            Rect::from_min_size(pos2(left, bounds.top()), vec2(width, height));
                        if ui.is_rect_visible(rect) {
                            visible_tiles.push((index, rect));
                        }
                    }
                }

                // Activate the clicked pane before painting any terminal so only
                // the active session will process keyboard input in this frame.
                let pointer = ui
                    .input(|input| input.pointer.interact_pos())
                    .filter(|pos| ui.is_enabled() && ui.clip_rect().contains(*pos));
                let under_pointer = pointer
                    .and_then(|pos| visible_tiles.iter().find(|(_, rect)| rect.contains(pos)));
                if let (Some(pointer), Some(&(index, rect))) = (pointer, under_pointer)
                    && !close_rect(rect).contains(pointer)
                    && ui.input(|input| input.pointer.any_pressed())
                {
                    self.active = Some(self.tabs[index].id.clone());
                }
                let drop_target = under_pointer.and_then(|&(index, _)| {
                    let source = DragAndDrop::payload::<DraggedTile>(ui.ctx())?;
                    (source.0 != self.tabs[index].id).then_some((source, index))
                });
                if let Some((source, index)) = &drop_target
                    && ui.input(|input| input.pointer.button_released(PointerButton::Primary))
                {
                    swap = Some((source.0.clone(), self.tabs[*index].id.clone()));
                    DragAndDrop::take_payload::<DraggedTile>(ui.ctx());
                }

                for (index, rect) in visible_tiles {
                    let ai_open = self.ssh_session_ai_open(&self.tabs[index].id);
                    let tab = &mut self.tabs[index];
                    let active = self.active.as_ref() == Some(&tab.id);
                    let header = Rect::from_min_size(rect.min, vec2(rect.width(), TITLE_HEIGHT));
                    let close_slot = close_rect(rect);
                    let ai_slot = Rect::from_min_size(
                        close_slot.left_top() - vec2(AI_BUTTON_WIDTH, 0.),
                        vec2(AI_BUTTON_WIDTH, TITLE_HEIGHT),
                    );
                    let title_rect = Rect::from_min_max(header.min, ai_slot.left_bottom());
                    let body = Rect::from_min_max(pos2(rect.left(), header.bottom()), rect.max);
                    let painter = ui
                        .painter()
                        .with_clip_rect(ui.clip_rect().intersect(header));
                    painter.rect_filled(
                        header,
                        0,
                        if active {
                            theme::TREE_SELECTED
                        } else {
                            theme::NAV_BACKGROUND
                        },
                    );
                    let title = super::tab_strip::title(tab);
                    painter
                        .with_clip_rect(ui.clip_rect().intersect(title_rect))
                        .text(
                            header.left_center() + vec2(8., 0.),
                            Align2::LEFT_CENTER,
                            title.as_ref(),
                            theme::java_font(12.),
                            Color32::from_gray(51),
                        );
                    let title_response = ui
                        .interact(
                            title_rect,
                            ui.make_persistent_id(("ssh-tile-title", &tab.id)),
                            egui::Sense::click_and_drag(),
                        )
                        .on_hover_cursor(egui::CursorIcon::Grab)
                        .on_hover_text(title.as_ref());
                    if title_response.drag_started_by(PointerButton::Primary) {
                        DragAndDrop::set_payload(ui.ctx(), DraggedTile(tab.id.clone()));
                    }
                    if title_response.dragged_by(PointerButton::Primary) {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    }
                    title_response.context_menu(|ui| {
                        if let Some(action) = super::terminal_config::menu(ui, tab) {
                            tab_action = Some((tab.id.clone(), action));
                        }
                    });
                    let mut controls = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt((&tab.id, "tile-actions"))
                            .max_rect(header),
                    );
                    controls.set_clip_rect(ui.clip_rect().intersect(header));
                    if ai_button(&controls, ai_slot, ai_open) {
                        intents.push((tab.id.clone(), panels::Intent::SshAi));
                    }
                    if super::tab_strip::close_button(&controls, close_slot, &tab.id)
                        .on_hover_text("关闭会话")
                        .clicked()
                    {
                        close = Some(tab.id.clone());
                    }
                    if close.as_ref() == Some(&tab.id) {
                        continue;
                    }
                    let mut pane = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt(("ssh-tile", &tab.id))
                            .max_rect(body),
                    );
                    pane.set_clip_rect(ui.clip_rect().intersect(body));
                    if let Some(intent) = panels::terminal::render_tile(
                        &mut pane,
                        tab,
                        &mut self.icons,
                        active,
                        workspace_footer != Some(&tab.id),
                    ) {
                        intents.push((tab.id.clone(), intent));
                    }
                    ui.painter().rect_stroke(
                        rect,
                        0,
                        if drop_target
                            .as_ref()
                            .is_some_and(|(_, target)| index == *target)
                        {
                            Stroke::new(2.0, Color32::from_rgb(62, 130, 202))
                        } else {
                            Stroke::new(1.0, theme::DIVIDER)
                        },
                        StrokeKind::Inside,
                    );
                }
            });
        });
        for (id, intent) in intents {
            self.handle_intent(&id, intent);
        }
        if let Some((id, action)) = tab_action {
            self.terminal_tab_action(&id, action);
        }
        if let Some((source, target)) = swap
            && let Some(from) = self.ssh_tile_order.iter().position(|id| id == &source)
            && let Some(to) = self.ssh_tile_order.iter().position(|id| id == &target)
        {
            self.ssh_tile_order.swap(from, to);
            ui.ctx().request_repaint();
        }
        if let Some(id) = close {
            self.request_tab_close(id);
        }
        true
    }
}
