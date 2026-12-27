//! yobuild's own UI plugins: browser modules the page loads
//! (`/ui-plugins/<name>.js`), built into the binary. A manifest names one
//! as `rutis = "yobuild:<name>"` (the name it had as a rutis plugin);
//! nothing runs for it outside the page.

use super::protocol::UiPlugin;
use super::Session;

/// One of yobuild's own UI plugins.
#[derive(Debug, Clone, Copy)]
pub struct Builtin {
    pub name: &'static str,
    /// The tools whose results it draws (`renderTool`).
    pub tools: &'static [&'static str],
    /// Whether it adds a side panel (`mountPanel`).
    pub panel: bool,
    /// Its module, as the page imports it.
    pub module: &'static str,
}

/// Every UI plugin yobuild has.
pub const BUILTIN: &[Builtin] = &[
    Builtin {
        name: "todo-plan",
        tools: &["todo"],
        panel: false,
        module: include_str!("../../frontend/plugins/ui/todo-plan.js"),
    },
    Builtin {
        name: "search-links",
        tools: &["advanced_search", "platform_search", "web_search"],
        panel: true,
        module: include_str!("../../frontend/plugins/ui/search-links.js"),
    },
];

/// The UI plugin of this name, if yobuild has one.
pub fn builtin(name: &str) -> Option<&'static Builtin> {
    BUILTIN.iter().find(|b| b.name == name)
}

impl Builtin {
    /// Offer it to the session's frontends, under `name` (a manifest may
    /// rename it). The version it was given; `None` for an empty name.
    pub fn add_to(&self, session: &Session, name: &str) -> Option<u64> {
        let plugin = UiPlugin {
            name: name.to_owned(),
            tools: self.tools.iter().map(|t| (*t).to_owned()).collect(),
            panel: self.panel,
            version: 0,
        };
        session.add_ui_plugin(plugin, self.module)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_is_a_module_the_page_can_use() {
        for plugin in BUILTIN {
            let draws = plugin.module.contains("export function renderTool");
            let panel = plugin.module.contains("export function mountPanel");
            assert!(draws || panel, "{}", plugin.name);
            assert_eq!(panel, plugin.panel, "{}", plugin.name);
            assert_eq!(draws, !plugin.tools.is_empty(), "{}", plugin.name);
            assert!(builtin(plugin.name).is_some());
        }
        assert!(builtin("terminal-ui").is_none());
    }
}
