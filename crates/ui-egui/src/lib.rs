pub mod app;
mod panels;
mod row_selection;
mod tabs;
pub mod tasks;
pub use app::TomatoApp;
mod asset_bytes;
mod compact_menu;
mod development;
mod font_assets;
pub use font_assets::configure_text_renderer;
mod icons;
mod item_hover;
mod native_checkbox;
mod native_dialog;
mod native_scrollbar;
mod native_tabs;
mod table_style;
mod theme;

mod gpu_rdp;
mod gpu_video;
pub use gpu_rdp::enable_gpu_rdp;
pub use gpu_video::enable_gpu_video;
#[cfg(windows)]
pub use tabs::desktop::enable_windows_adb_clipboard;
