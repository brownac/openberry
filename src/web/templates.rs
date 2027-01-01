use std::sync::{Arc, RwLock};
use std::time::SystemTime;

use minijinja::value::{Kwargs, Value};
use minijinja::{AutoEscape, Environment, UndefinedBehavior};

use crate::dev;
use crate::i18n;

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
    "reports_visit.html",
    "insights.html",
    "notifications.html",
    "settings.html",
    "import_review.html",
    "import_jobs.html",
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

fn kwargs_to_args(kwargs: Kwargs) -> Vec<(String, String)> {
    let names: Vec<String> = kwargs.args().map(str::to_string).collect();
    names
        .into_iter()
        .filter_map(|name| match kwargs.get::<Value>(&name) {
            Ok(value) if value.is_undefined() || value.is_none() => None,
            Ok(value) => Some((name, value.to_string())),
            Err(_) => None,
        })
        .collect()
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

    env.add_global("locale", i18n::locale());
    env.add_global("text_dir", i18n::text_direction());
    env.add_global("client_i18n_json", i18n::client_json());

    env.add_function("t", |key: &str, kwargs: Kwargs| -> String {
        let args = kwargs_to_args(kwargs);
        let borrowed: Vec<(&str, String)> = args
            .iter()
            .map(|(key, value)| (key.as_str(), value.clone()))
            .collect();
        i18n::trf(key, &borrowed)
    });
    env.add_function("tn", |key: &str, count: i64, kwargs: Kwargs| -> String {
        let args = kwargs_to_args(kwargs);
        let borrowed: Vec<(&str, String)> = args
            .iter()
            .map(|(key, value)| (key.as_str(), value.clone()))
            .collect();
        i18n::trnf(key, count, &borrowed)
    });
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
    add!("reports_visit.html");
    add!("insights.html");
    add!("notifications.html");
    add!("settings.html");
    add!("import_review.html");
    add!("import_jobs.html");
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
