pub mod controllers;
pub mod guide_view;
pub mod history_view;
pub mod menus;
pub mod root;
pub mod settings_view;
pub mod terms_view;
pub mod tool_manager_view;
pub mod update_widget;
pub mod workspace_shell;

pub use menus::build_app_menus;
pub use root::{ActiveScreen, AppRootView, AppServices, build_main_window_options};
pub use terms_view::{TermsEvent, TermsView};
pub use workspace_shell::{WorkspaceEvent, WorkspaceShellView};
