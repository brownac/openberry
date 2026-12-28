use std::sync::{Arc, RwLock};
use std::time::SystemTime;

use minijinja::{AutoEscape, Environment, UndefinedBehavior};

use crate::dev;

pub(super) const TEMPLATE_NAMES: [&str; 18] = [
    "base.html",
    "login.html",
    "signup.html",
    "app.html",
    "home.html",
    "home_content.html",
    "edit_event.html",
    "reports.html",
    "reports_export.html",
    "insights.html",
    "notifications.html",
    "settings.html",
    "import_review.html",
    "import_jobs.html",
    "backup_review.html",
    "offline.html",
    "error.html",
    "form_error.html",
];

/// Templates are embedded in release builds and reloaded from `templates/` in dev mode.
pub(super) struct TemplateCache {
    dev_reload: bool,
    slot: RwLock<TemplateSlot>,
}

struct TemplateSlot {
    env: Arc<Environment<'static>>,
    stamp: Option<(SystemTime, u64)>,
}

impl TemplateCache {
    pub(super) fn from_embedded() -> Result<Self, String> {
        Ok(Self {
            dev_reload: false,
            slot: RwLock::new(TemplateSlot {
                env: Arc::new(load_templates()?),
                stamp: None,
            }),
        })
    }

    pub(super) fn from_disk() -> Result<Self, String> {
        Ok(Self {
            dev_reload: true,
            slot: RwLock::new(TemplateSlot {
                env: Arc::new(load_disk_templates()?),
                stamp: Some(dev::templates_signature()),
            }),
        })
    }

    pub(super) fn env(&self) -> Arc<Environment<'static>> {
        if self.dev_reload {
            self.reload_if_changed();
        }
        let slot = self.slot.read().unwrap_or_else(|err| err.into_inner());
        slot.env.clone()
    }

    fn reload_if_changed(&self) {
        let stamp = dev::templates_signature();
        {
            let slot = self.slot.read().unwrap_or_else(|err| err.into_inner());
            if slot.stamp == Some(stamp) {
                return;
            }
        }
        let mut slot = self.slot.write().unwrap_or_else(|err| err.into_inner());
        if slot.stamp == Some(stamp) {
            return;
        }
        slot.stamp = Some(stamp);
        match load_disk_templates() {
            Ok(env) => {
                slot.env = Arc::new(env);
                tracing::info!("dev: templates reloaded");
            }
            Err(err) => {
                tracing::warn!(error = %err, "dev: template reload failed, keeping the previous version");
            }
        }
    }
}

fn base_environment() -> Environment<'static> {
    let mut env = Environment::new();
    env.set_auto_escape_callback(|name| {
        if name.ends_with(".html") {
            AutoEscape::Html
        } else {
            AutoEscape::None
        }
    });
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    env
}

fn load_templates() -> Result<Environment<'static>, String> {
    let mut env = base_environment();

    macro_rules! add {
        ($name:literal) => {
            env.add_template($name, include_str!(concat!("../../templates/", $name)))
                .map_err(|err| format!("template {}: {err}", $name))?;
        };
    }

    add!("base.html");
    add!("login.html");
    add!("signup.html");
    add!("app.html");
    add!("home.html");
    add!("home_content.html");
    add!("edit_event.html");
    add!("reports.html");
    add!("reports_export.html");
    add!("insights.html");
    add!("notifications.html");
    add!("settings.html");
    add!("import_review.html");
    add!("import_jobs.html");
    add!("backup_review.html");
    add!("offline.html");
    add!("error.html");
    add!("form_error.html");

    Ok(env)
}

#[cfg(test)]
mod tests {
    use super::TemplateCache;

    #[test]
    fn embedded_templates_parse() {
        assert!(TemplateCache::from_embedded().is_ok());
    }
}

fn load_disk_templates() -> Result<Environment<'static>, String> {
    let dir = dev::manifest_dir().join("templates");
    let mut env = base_environment();
    for name in TEMPLATE_NAMES {
        let source = std::fs::read_to_string(dir.join(name))
            .map_err(|err| format!("template {name}: {err}"))?;
        env.add_template_owned(name, source)
            .map_err(|err| format!("template {name}: {err}"))?;
    }
    Ok(env)
}
