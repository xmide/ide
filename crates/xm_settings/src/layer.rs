//! One settings file: the values it gives, and what is wrong in it.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use gpui::SharedString;

use crate::{SettingsRegistry, Value};

/// Something in a settings file that cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub file: PathBuf,
    /// The setting it is about. `None` if it is the whole file that cannot be read.
    pub key: Option<String>,
    pub reason: String,
}

/// The text of a file, `None` if there is no such file; or why it cannot be read.
pub type FileText = Result<Option<String>, String>;

pub(crate) fn read_file(path: &Path) -> FileText {
    match xm_project::read_whole(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(None)
        }
        Err(error) => Err(error.to_string()),
    }
}

/// What a settings file says.
pub(crate) struct Layer {
    pub file: PathBuf,
    /// What `values` and `problems` come from.
    pub text: FileText,
    pub values: HashMap<SharedString, Value>,
    /// The values of settings of plugins that are not there now.
    pub kept: HashMap<SharedString, Value>,
    pub problems: Vec<Problem>,
    /// Whether the file could be read once, also if it is not there.
    pub is_known: bool,
    /// The number of the reading that is under way: there is one at a time, whatever the disk
    /// takes, and what another one brings counts for nothing.
    pub reading: Option<u64>,
    /// Whoever writes the file has this too for as long as that takes.
    pub writing: Arc<()>,
    /// When its project was opened.
    pub since: Option<Instant>,
}

impl Layer {
    /// The layer of `file`, as if there were no such file until it is [updated](Self::update).
    pub fn new(file: PathBuf) -> Self {
        Self {
            file,
            text: Ok(None),
            values: HashMap::new(),
            kept: HashMap::new(),
            problems: Vec::new(),
            is_known: false,
            reading: None,
            writing: Arc::default(),
            since: None,
        }
    }

    /// Takes what the file has now. A file that cannot be read, or is not TOML (as while it
    /// is being written by hand), leaves the values it last gave.
    pub fn update(&mut self, text: FileText, registry: &SettingsRegistry) {
        self.text = text;
        self.apply(registry);
    }

    /// Reads the text it has again, for the settings of `registry`.
    pub fn apply(&mut self, registry: &SettingsRegistry) {
        self.problems.clear();
        let table = match &self.text {
            Ok(text) => parse(text.as_deref().unwrap_or_default()),
            Err(error) => Err(error.clone()),
        };
        match table {
            Ok(table) => {
                self.values.clear();
                self.kept.clear();
                self.take(&table, "", registry);
            }
            Err(reason) => self.report(None, reason),
        }
    }

    /// Takes the values of `table`, which is the group `group` of the file.
    pub fn take(&mut self, table: &toml::Table, group: &str, registry: &SettingsRegistry) {
        for (name, value) in table {
            let key = match group {
                "" => name.clone(),
                _ => format!("{group}.{name}"),
            };
            if let Some(setting) = registry.get(&key) {
                match setting.kind.read(value) {
                    Ok(value) => {
                        self.values.insert(key.into(), value);
                    }
                    Err(reason) => self.report(Some(key), reason),
                }
            } else if let (toml::Value::Table(inner), true) = (value, registry.is_group(&key)) {
                self.take(inner, &key, registry);
            } else if let (toml::Value::Table(inner), true) =
                (value, registry.is_of_absent_plugin(&key, true))
            {
                self.take(inner, &key, registry);
            } else if registry.is_of_absent_plugin(&key, false) {
                // For when its plugin comes back.
                if let Some(value) = Value::from_toml(value) {
                    self.kept.insert(key.into(), value);
                }
            } else {
                self.report(Some(key), "there is no such setting".into());
            }
        }
    }

    fn report(&mut self, key: Option<String>, reason: String) {
        self.problems.push(Problem {
            file: self.file.clone(),
            key,
            reason,
        });
    }
}

/// The text of a settings file as TOML, or what is wrong with it and in which line.
fn parse(text: &str) -> Result<toml::Table, String> {
    toml::from_str(text).map_err(|error: toml::de::Error| {
        let before = error.span().and_then(|span| text.get(..span.start));
        let line = before.map(|before| before.matches('\n').count() + 1);
        let line = line
            .map(|line| format!("line {line}: "))
            .unwrap_or_default();
        format!("{line}{}", error.message())
    })
}
