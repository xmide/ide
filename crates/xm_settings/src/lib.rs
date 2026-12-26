//! The user's settings.
//!
//! The code that reads a setting declares it, as a [`Setting`] in the [`SettingsRegistry`]:
//! its key, the values it can have, its default and what it does. Values come from TOML
//! files, which can have comments:
//!
//! ```toml
//! # Settings are in groups: this one is `editor.font_size`.
//! [editor]
//! font_size = 14
//! ```
//!
//! Some settings can have a value of their own for a language, which goes before all others
//! in its files ([`Setting::per_language`]):
//!
//! ```toml
//! [languages.rust]
//! editor.tab_size = 2
//! ```
//!
//! There is a file of the user and one in each project ([`PROJECT_FILE`]). What the project
//! says goes before what the user says, and both before the default. What is wrong in a file
//! is a [`Problem`], and as if it were not written: the rest of the file counts.
//!
//! [`Settings`] is one entity for the application, kept as a global. It looks at its files
//! over and over, and says which settings changed ([`SettingsEvent`]), so changing a file
//! needs no restart.

mod layer;
mod registry;
mod write;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;

use gpui::{App, AppContext, Context, Entity, EventEmitter, Global, SharedString, Task};

use layer::{FileText, Layer, read_file};

pub use layer::Problem;
pub use registry::{
    FromValue, Kind, RegisterError, Setting, SettingsRegistry, Value, language_key,
};

/// Where the settings of a project are, from its folder.
pub const PROJECT_FILE: &str = ".xmide/settings.toml";

/// How often the files are read. They are few and small. Unlike the system's notifications,
/// this also sees a file whose folder was not there yet, and one that is a link to a file
/// kept elsewhere, as the user's often is.
pub const READ_INTERVAL: Duration = Duration::from_millis(500);

/// A change in the settings.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingsEvent {
    /// These settings have another value in the project in this folder or, with `None`,
    /// where there is no project. A change of the user's file is told once for each.
    Changed {
        project: Option<Arc<Path>>,
        keys: Vec<SharedString>,
    },
    /// A file changed, and these are the problems it has now: at least one.
    Problems(Vec<Problem>),
}

/// Every setting and its value, everywhere.
pub struct Settings {
    registry: SettingsRegistry,
    user: Option<Layer>,
    /// The projects that are open, by folder. One ends when nobody has its folder any more.
    projects: Vec<(Weak<Path>, Layer)>,
    _reading: Task<()>,
}

impl EventEmitter<SettingsEvent> for Settings {}

struct GlobalSettings(Entity<Settings>);

impl Global for GlobalSettings {}

impl Settings {
    /// Makes the application's settings: those of `registry`, with the values `user_file`
    /// gives them, if there is such a place. The events are of what changes after this: what
    /// is wrong in the file already is in [`Self::problems`].
    pub fn init(
        registry: SettingsRegistry,
        user_file: Option<PathBuf>,
        cx: &mut App,
    ) -> Entity<Self> {
        let settings = cx.new(|cx| Self {
            registry,
            user: user_file.map(Layer::new),
            projects: Vec::new(),
            _reading: cx.spawn(async move |settings, cx| {
                loop {
                    cx.background_executor().timer(READ_INTERVAL).await;
                    let Ok(files) = settings.update(cx, |settings: &mut Self, _| settings.files())
                    else {
                        return;
                    };
                    let read = cx.background_spawn(async move { read_all(files) }).await;
                    let _ = settings.update(cx, |settings, cx| settings.take(read, cx));
                }
            }),
        });
        // Not by the task: the first window is drawn with the user's settings.
        settings.update(cx, |settings, cx| {
            let read = read_all(settings.files());
            settings.take(read, cx);
        });
        cx.set_global(GlobalSettings(settings.clone()));
        settings
    }

    /// The application's settings. `None` before [`Self::init`].
    pub fn global(cx: &App) -> Option<Entity<Self>> {
        Some(cx.try_global::<GlobalSettings>()?.0.clone())
    }

    /// Every setting there is.
    pub fn registry(&self) -> &SettingsRegistry {
        &self.registry
    }

    /// Reads the settings of the project in `folder` from now on, for as long as what this
    /// returns, or a clone of it, is kept.
    #[must_use = "the project's settings are forgotten when this is dropped"]
    pub fn open_project(&mut self, folder: &Path, cx: &mut Context<Self>) -> Arc<Path> {
        let known = self.projects.iter().filter_map(|(it, _)| it.upgrade());
        if let Some(known) = known.into_iter().find(|it| **it == *folder) {
            return known;
        }
        let project: Arc<Path> = folder.into();
        let file = folder.join(PROJECT_FILE);
        let read = read_all(vec![file.clone()]);
        let layer = Layer::new(file);
        self.projects.push((Arc::downgrade(&project), layer));
        self.take(read, cx);
        project
    }

    /// What the file of the project in the folder `project`, which is open, says or, with
    /// `None`, the user's.
    fn layer(&self, project: Option<&Path>) -> Option<&Layer> {
        let Some(project) = project else {
            return self.user.as_ref();
        };
        let is_it =
            |(it, _): &&(Weak<Path>, Layer)| it.upgrade().is_some_and(|folder| *folder == *project);
        self.projects.iter().find(is_it).map(|(_, layer)| layer)
    }

    /// The settings file of that project or, with `None`, the user's.
    pub fn file(&self, project: Option<&Path>) -> Option<&Path> {
        self.layer(project).map(|layer| layer.file.as_path())
    }

    /// The value that file gives to the setting `key`, if it does.
    pub fn set_in(&self, key: &str, project: Option<&Path>) -> Option<&Value> {
        self.layer(project)?.values.get(key)
    }

    /// The value of the setting `key` in the project in the folder `project`, which is open,
    /// or where there is no project. `None` if there is no such setting. Of a map this is
    /// only what one file says: all of it is [`Self::map`].
    pub fn value(&self, key: &str, project: Option<&Path>) -> Option<&Value> {
        let of_project = project.and_then(|project| self.layer(Some(project)));
        let mut layers = of_project.into_iter().chain(&self.user);
        layers
            .find_map(|layer| layer.values.get(key))
            .or_else(|| self.registry.get(key).map(|setting| &setting.default))
    }

    /// The value that is for `language` itself, if one of the files that count gives it one:
    /// the project's, or else the user's.
    pub fn value_for_language(
        &self,
        key: &str,
        language: &str,
        project: Option<&Path>,
    ) -> Option<&Value> {
        let key = language_key(language, key);
        let of_project = project.and_then(|project| self.set_in(&key, Some(project)));
        of_project.or_else(|| self.set_in(&key, None))
    }

    /// All that the map `key` has there, by name: what its default has, then what the user's
    /// file says, then the project's. A name that a later one also has takes its value.
    pub fn map(&self, key: &str, project: Option<&Path>) -> BTreeMap<String, Value> {
        let default = self.registry.get(key).map(|setting| &setting.default);
        let of_project = project.and_then(|project| self.layer(Some(project)));
        let layers = self.user.iter().chain(of_project);
        let set = layers.filter_map(|layer| layer.values.get(key));
        let mut all = BTreeMap::new();
        for value in default.into_iter().chain(set) {
            if let Value::Map(more) = value {
                all.extend(more.clone());
            }
        }
        all
    }

    /// The same as a Rust type. `None` also if the setting is of another type.
    pub fn get<T: FromValue>(&self, key: &str, project: Option<&Path>) -> Option<T> {
        self.value(key, project).and_then(T::from_value)
    }

    /// Writes `value` as that of the setting `key` in the file of `project`, which is open,
    /// or the user's, and applies it. With `None` the setting is taken out of that file. The
    /// file is made if there is none, and the rest of it stays as it is.
    ///
    /// # Errors
    /// Why not, for the user; nothing is written then. The setting cannot have that value, or
    /// the file is not one it can be written in.
    pub fn set(
        &mut self,
        key: &str,
        value: Option<&Value>,
        project: Option<&Path>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let setting = self.registry.get(key).ok_or("there is no such setting")?;
        value.map_or(Ok(()), |value| setting.kind.check(value))?;
        self.write(project, |text| write::with_value(text, key, value), cx)
    }

    /// Writes `value` as what the map `key` has for `name` in the file of `project`, which
    /// is open, or the user's, and applies it; with `None`, takes the name out of that file.
    /// What the map has for other names there, and the rest of the file, stay as they are.
    ///
    /// # Errors
    /// As [`Self::set`], and if the setting is not a map.
    pub fn set_entry(
        &mut self,
        key: &str,
        name: &str,
        value: Option<&Value>,
        project: Option<&Path>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let setting = self.registry.get(key).ok_or("there is no such setting")?;
        if !matches!(setting.kind, Kind::Map { .. }) {
            return Err("it is not a setting with names".into());
        }
        if name.is_empty() {
            return Err("a name is needed".into());
        }
        if let Some(value) = value {
            let one = Value::Map([(name.to_owned(), value.clone())].into());
            setting.kind.check(&one)?;
        }
        self.write(
            project,
            |text| write::with_entry(text, key, name, value),
            cx,
        )
    }

    /// Every setting that the user's file gives a value, with it, also those of plugins that
    /// are not there now. What is wrong in the file is not among them.
    ///
    /// # Errors
    /// Why the file cannot be read, for the user.
    pub fn said_by_user(&self) -> Result<BTreeMap<SharedString, Value>, String> {
        let user = self.user.as_ref().ok_or("there is no file for them")?;
        if let Some(problem) = user.problems.iter().find(|it| it.key.is_none()) {
            return Err(problem.reason.clone());
        }
        let all = user.values.iter().chain(&user.kept);
        Ok(all
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect())
    }

    /// Writes the values of `table`, which is as a settings file is, in the user's file, and
    /// applies them. The settings that `table` has not, and the rest of the file, stay as they
    /// are. Returns how many it has that can be used, and what is wrong with the others.
    ///
    /// # Errors
    /// Why not, for the user; nothing is written then.
    pub fn set_all(
        &mut self,
        table: &toml::Table,
        cx: &mut Context<Self>,
    ) -> Result<(usize, Vec<Problem>), String> {
        let mut new = Layer::new(PathBuf::new());
        new.take(table, "", &self.registry);
        let values = new
            .values
            .into_iter()
            .chain(new.kept)
            .collect::<BTreeMap<_, _>>();
        self.set_values(&values, cx)?;
        Ok((values.len(), new.problems))
    }

    /// Writes each of `values`, by its key, in the user's file at once, and applies them.
    /// Those that the file has already are not written again. They are values that the
    /// settings can have.
    ///
    /// # Errors
    /// Why not, for the user; nothing is written then.
    pub fn set_values(
        &mut self,
        values: &BTreeMap<SharedString, Value>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let registry = self.registry.clone();
        let change = |text: &str| {
            // Those it has already are not written again: a list may have comments in it.
            let mut now = Layer::new(PathBuf::new());
            now.update(Ok(Some(text.to_owned())), &registry);
            let has = |key: &SharedString| now.values.get(key).or_else(|| now.kept.get(key));
            let all = values.iter();
            let mut all = all.filter(|(key, value)| has(key) != Some(*value));
            all.try_fold(text.to_owned(), |text, (key, value)| {
                write::with_value(&text, key, Some(value))
            })
        };
        self.write(None, change, cx)
    }

    /// Makes `change` in the text of the file of `project`, or of the user's, and takes what
    /// it says then.
    fn write(
        &mut self,
        project: Option<&Path>,
        change: impl FnOnce(&str) -> Result<String, String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let file = self.file(project).ok_or("there is no file for it")?;
        let file = file.to_path_buf();
        // As it is now, which may not have been read yet.
        let old = read_file(&file)?;
        let text = change(old.as_deref().unwrap_or_default())?;
        if old.as_ref() != Some(&text) {
            let folder = file.parent().map_or(Ok(()), std::fs::create_dir_all);
            let written = folder.and_then(|()| std::fs::write(&file, &text));
            written.map_err(|error| format!("the file could not be written: {error}"))?;
        }
        self.take(vec![(file, Ok(Some(text)))], cx);
        Ok(())
    }

    /// What is wrong in the files now.
    pub fn problems(&self) -> impl Iterator<Item = &Problem> {
        let projects = self.projects.iter().map(|(_, layer)| layer);
        let layers = self.user.iter().chain(projects);
        layers.flat_map(|layer| &layer.problems)
    }

    fn files(&self) -> Vec<PathBuf> {
        let projects = self.projects.iter().map(|(_, layer)| layer);
        let layers = self.user.iter().chain(projects);
        layers.map(|layer| layer.file.clone()).collect()
    }

    /// The folders of the projects that are open.
    pub fn projects(&self) -> impl Iterator<Item = Arc<Path>> + '_ {
        self.projects.iter().filter_map(|(it, _)| it.upgrade())
    }

    /// Where a setting can have a value of its own: no project, and each one that is open.
    fn places(&self) -> Vec<Option<Arc<Path>>> {
        let projects = self.projects.iter().filter_map(|(it, _)| it.upgrade());
        std::iter::once(None).chain(projects.map(Some)).collect()
    }

    /// The value of every setting in `place`, by key, and those the languages have.
    fn values_in(&self, place: Option<&Path>) -> BTreeMap<SharedString, Value> {
        let settings = self.registry.all();
        let mut values: BTreeMap<_, _> = settings
            .map(|it| (it.key.clone(), it.default.clone()))
            .collect();
        let of_project = place.and_then(|project| self.layer(Some(project)));
        for layer in self.user.iter().chain(of_project) {
            for (key, value) in &layer.values {
                match (values.get_mut(key), value) {
                    // As `Self::map`: a change in either file is one of the map.
                    (Some(Value::Map(all)), Value::Map(more)) => all.extend(more.clone()),
                    _ => drop(values.insert(key.clone(), value.clone())),
                }
            }
        }
        values
    }

    /// Adds the settings of the plugin `id`, called `name`, or puts them in place of those it
    /// had: the files are read again with them, and what changes is told.
    ///
    /// # Errors
    /// As [`SettingsRegistry::register_plugin`]; nothing changes then.
    pub fn add_plugin(
        &mut self,
        id: &str,
        name: &str,
        settings: Vec<Setting>,
        cx: &mut Context<Self>,
    ) -> Result<(), RegisterError> {
        let mut registry = self.registry.clone();
        registry.register_plugin(id, name, settings)?;
        self.change_registry(registry, cx);
        Ok(())
    }

    /// Takes out the settings of the plugin `id`. Their values stay in the files, and are not
    /// reported as mistakes.
    pub fn remove_plugin(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut registry = self.registry.clone();
        registry.unregister_plugin(id);
        self.change_registry(registry, cx);
    }

    fn change_registry(&mut self, registry: SettingsRegistry, cx: &mut Context<Self>) {
        let (places, before) = self.values_everywhere();
        self.registry = registry;
        let projects = self.projects.iter_mut().map(|(_, layer)| layer);
        for layer in self.user.iter_mut().chain(projects) {
            let problems = std::mem::take(&mut layer.problems);
            layer.apply(&self.registry);
            // Those told already are not told again.
            if layer.problems.iter().any(|it| !problems.contains(it)) {
                cx.emit(SettingsEvent::Problems(layer.problems.clone()));
            }
        }
        self.tell_changes(places, before, cx);
    }

    /// Where a setting can have a value of its own, and the values there.
    #[expect(clippy::type_complexity, reason = "said by the names")]
    fn values_everywhere(
        &mut self,
    ) -> (Vec<Option<Arc<Path>>>, Vec<BTreeMap<SharedString, Value>>) {
        self.projects.retain(|(it, _)| it.strong_count() > 0);
        let places = self.places();
        let before = places
            .iter()
            .map(|place| self.values_in(place.as_deref()))
            .collect();
        (places, before)
    }

    /// Takes what was read from the files, and says what is different.
    fn take(&mut self, read: Vec<(PathBuf, FileText)>, cx: &mut Context<Self>) {
        let (places, before) = self.values_everywhere();

        let mut changed = false;
        for (file, text) in read {
            let projects = self.projects.iter_mut().map(|(_, layer)| layer);
            let mut layers = self.user.iter_mut().chain(projects);
            // Gone if its project was closed while it was read.
            let Some(layer) = layers.find(|layer| layer.file == file) else {
                continue;
            };
            if layer.update(text, &self.registry) {
                changed = true;
                if !layer.problems.is_empty() {
                    cx.emit(SettingsEvent::Problems(layer.problems.clone()));
                }
            }
        }
        if changed {
            self.tell_changes(places, before, cx);
        }
    }

    /// Says which values are different in each place from those `before`.
    fn tell_changes(
        &self,
        places: Vec<Option<Arc<Path>>>,
        before: Vec<BTreeMap<SharedString, Value>>,
        cx: &mut Context<Self>,
    ) {
        for (project, before) in places.into_iter().zip(before) {
            let after = self.values_in(project.as_deref());
            let keys: BTreeSet<_> = before.keys().chain(after.keys()).collect();
            let keys = keys.into_iter().cloned();
            let keys: Vec<_> = keys
                .filter(|key| before.get(key) != after.get(key))
                .collect();
            if !keys.is_empty() {
                cx.emit(SettingsEvent::Changed { project, keys });
            }
        }
    }
}

fn read_all(files: Vec<PathBuf>) -> Vec<(PathBuf, FileText)> {
    let read = |file: PathBuf| {
        let text = read_file(&file);
        (file, text)
    };
    files.into_iter().map(read).collect()
}

#[cfg(test)]
mod tests;
