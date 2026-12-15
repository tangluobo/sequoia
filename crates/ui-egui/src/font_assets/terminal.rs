//! One replaceable terminal face; enumerate/load installed fonts off the UI thread.
use egui::{Context, FontFamily, FontId, Id};
use resvg::usvg::fontdb::{Database, Family, Query};
use std::sync::{Arc, Mutex, OnceLock};
#[cfg(test)]
mod tests;
#[derive(Default)]
struct State {
    requested: Option<String>,
    listing: bool,
    working: bool,
}

struct Catalog {
    database: Database,
    names: Arc<[String]>,
}

impl Catalog {
    fn load() -> Self {
        let mut database = Database::new();
        database.load_system_fonts();
        Self::new(database)
    }

    fn new(database: Database) -> Self {
        let mut names: Vec<_> = database
            .faces()
            .flat_map(|face| face.families.iter().map(|(name, _)| name))
            .filter(|name| !name.trim().is_empty() && !name.eq_ignore_ascii_case("monospace"))
            .cloned()
            .collect();
        names.sort_unstable();
        names.dedup();
        names.insert(0, "monospace".into());
        Self {
            database,
            names: names.into(),
        }
    }

    fn font(&self, name: &str) -> Option<Arc<egui::FontData>> {
        let id = self.database.query(&Query {
            families: &[Family::Name(name)],
            ..Default::default()
        })?;
        self.database.with_face_data(id, |bytes, index| {
            let mut font = egui::FontData::from_owned(bytes.to_vec());
            font.index = index;
            Arc::new(font)
        })
    }
}

fn catalog(ctx: &Context) -> Arc<OnceLock<Catalog>> {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Arc<OnceLock<Catalog>>>(Id::new("terminal-system-fonts"))
            .clone()
    })
}

fn state(ctx: &Context, preview: bool) -> Arc<Mutex<State>> {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Arc<Mutex<State>>>(Id::new(("terminal-font-state", preview)))
            .clone()
    })
}
pub(crate) fn font(ctx: &Context, size: f32) -> FontId {
    font_for(ctx, size, false)
}
fn font_for(ctx: &Context, size: f32, preview: bool) -> FontId {
    let family = FontFamily::Name(
        if preview {
            "ssh-preview"
        } else {
            "ssh-terminal"
        }
        .into(),
    );
    FontId::new(
        size,
        if ctx.fonts(|f| f.definitions().families.contains_key(&family)) {
            family
        } else {
            FontFamily::Monospace
        },
    )
}
pub(crate) fn preview(ctx: &Context, name: &str, size: f32) -> FontId {
    ensure_for(ctx, name, true);
    font_for(ctx, size, true)
}
pub(crate) fn ensure(ctx: &Context, name: &str) {
    ensure_for(ctx, name, false);
}
fn uses_default_family(name: &str) -> bool {
    name.eq_ignore_ascii_case("monospace") || name.eq_ignore_ascii_case("consolas") && cfg!(windows)
}

fn ensure_for(ctx: &Context, name: &str, preview: bool) {
    let family = FontFamily::Name(
        if preview {
            "ssh-preview"
        } else {
            "ssh-terminal"
        }
        .into(),
    );
    let slot = if preview {
        "terminal-preview-custom"
    } else {
        "terminal-custom"
    };
    let name = if name.trim().is_empty() {
        "monospace"
    } else {
        name.trim()
    }
    .to_owned();
    let state = state(ctx, preview);
    let mut current = match state.lock() {
        Ok(state) => state,
        Err(_) => return,
    };
    if current.requested.as_deref() == Some(&name) {
        return;
    }
    current.requested = Some(name.clone());
    if uses_default_family(&name) {
        super::update(ctx, |fonts| {
            fonts.font_data.remove(slot);
            fonts
                .families
                .insert(family, fonts.families[&FontFamily::Monospace].clone());
        });
        return;
    }
    if current.working {
        return;
    }
    current.working = true;
    drop(current);
    let catalog = catalog(ctx);
    let ctx = ctx.clone();
    let worker_state = state.clone();
    let spawned = std::thread::Builder::new()
        .name("terminal-font".into())
        .spawn(move || {
            loop {
                let name = match worker_state.lock() {
                    Ok(current) => current.requested.clone().unwrap_or_default(),
                    Err(_) => return,
                };
                let face = if uses_default_family(&name) {
                    None
                } else {
                    catalog.get_or_init(Catalog::load).font(&name)
                };
                // Holding this small lock also orders a late worker against a newer choice.
                let Ok(mut current) = worker_state.lock() else {
                    return;
                };
                if current.requested.as_deref() != Some(&name) {
                    continue;
                }
                current.working = false;
                if uses_default_family(&name) {
                    break;
                }
                super::update(&ctx, |fonts| {
                    let mut fallback = fonts.families[&FontFamily::Monospace].clone();
                    fonts.font_data.remove(slot);
                    if let Some(face) = face {
                        fonts.font_data.insert(slot.into(), face);
                        fallback.insert(0, slot.into());
                    }
                    fonts.families.insert(family.clone(), fallback);
                });
                ctx.request_repaint();
                break;
            }
        });
    if spawned.is_err()
        && let Ok(mut current) = state.lock()
    {
        current.working = false;
        current.requested = None;
    }
}
pub(crate) fn names(ctx: &Context) -> Option<Arc<[String]>> {
    let catalog = catalog(ctx);
    if let Some(loaded) = catalog.get() {
        return Some(loaded.names.clone());
    }
    let shared = state(ctx, false);
    {
        let mut state = shared.lock().ok()?;
        if state.listing {
            return None;
        }
        state.listing = true;
    }
    let ctx = ctx.clone();
    let spawned = std::thread::Builder::new()
        .name("terminal-font-list".into())
        .spawn(move || {
            catalog.get_or_init(Catalog::load);
            ctx.request_repaint();
        });
    if spawned.is_err()
        && let Ok(mut state) = shared.lock()
    {
        state.listing = false;
    }
    None
}
