//! What can be set: the settings their owners declare, and the values each can have.

use std::collections::BTreeMap;
use std::fmt;

use gpui::SharedString;

/// The value of a setting.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Integer(i64),
    Number(f64),
    Text(String),
    List(Vec<String>),
    /// A text or a list of texts for each of its names: see [`Kind::Map`].
    Map(BTreeMap<String, Value>),
}

impl Value {
    /// What `value` is, whatever setting it is of. `None` if no setting can have it.
    pub(crate) fn from_toml(value: &toml::Value) -> Option<Self> {
        Some(match value {
            toml::Value::Boolean(it) => Self::Bool(*it),
            toml::Value::Integer(it) => Self::Integer(*it),
            toml::Value::Float(it) => Self::Number(*it),
            toml::Value::String(it) => Self::Text(it.clone()),
            toml::Value::Array(all) => {
                let text = |it: &toml::Value| it.as_str().map(str::to_owned);
                Self::List(all.iter().map(text).collect::<Option<_>>()?)
            }
            toml::Value::Table(all) => {
                let one = |(name, it): (&String, _)| Some((name.clone(), Self::from_toml(it)?));
                Self::Map(all.iter().map(one).collect::<Option<_>>()?)
            }
            toml::Value::Datetime(_) => return None,
        })
    }
}

/// The value as the user reads it, without the marks of TOML.
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Bool(it) => it.fmt(f),
            Self::Integer(it) => it.fmt(f),
            Self::Number(it) => it.fmt(f),
            Self::Text(it) if it.is_empty() => f.write_str("(empty)"),
            Self::Text(it) => f.write_str(it),
            Self::List(all) if all.is_empty() => f.write_str("(empty)"),
            Self::List(all) => f.write_str(&all.join(", ")),
            Self::Map(all) if all.is_empty() => f.write_str("(empty)"),
            Self::Map(all) => {
                let all = all.iter().map(|(name, value)| format!("{name} = {value}"));
                f.write_str(&all.collect::<Vec<_>>().join("; "))
            }
        }
    }
}

/// A Rust type a [`Value`] can be read as.
pub trait FromValue: Sized {
    /// `None` if the value is of another type.
    fn from_value(value: &Value) -> Option<Self>;
}

macro_rules! from_value {
    ($($type:ty => $variant:ident),*) => {$(
        impl FromValue for $type {
            fn from_value(value: &Value) -> Option<Self> {
                match value {
                    Value::$variant(it) => Some(it.clone()),
                    _ => None,
                }
            }
        }
    )*};
}
from_value!(bool => Bool, i64 => Integer, f64 => Number, String => Text, Vec<String> => List);

/// The values a setting can have.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Bool,
    /// A whole number, from `min` to `max`.
    Integer {
        min: i64,
        max: i64,
    },
    /// Any number from `min` to `max`.
    Number {
        min: f64,
        max: f64,
    },
    Text,
    /// One of these texts.
    Choice(Vec<SharedString>),
    /// A list of texts.
    List,
    /// A text for each of the names the user gives, or with `lists` a list of texts: a table
    /// in the files. What the project's file says is added to what the user's says, name by
    /// name ([`crate::Settings::map`]), not put in its place.
    Map {
        lists: bool,
    },
}

impl Kind {
    /// The value a file gives to a setting of this kind.
    ///
    /// # Errors
    /// What is wrong with it, for the user.
    pub(crate) fn read(&self, value: &toml::Value) -> Result<Value, String> {
        let read = match (self, value) {
            (Self::Bool, toml::Value::Boolean(it)) => Some(Value::Bool(*it)),
            (Self::Integer { min, max }, toml::Value::Integer(it)) => {
                (min..=max).contains(&it).then_some(Value::Integer(*it))
            }
            (Self::Number { min, max }, toml::Value::Float(it)) => {
                (min..=max).contains(&it).then_some(Value::Number(*it))
            }
            // `14` is as good a number as `14.0`.
            (Self::Number { .. }, toml::Value::Integer(it)) => {
                return self.read(&toml::Value::Float(*it as f64));
            }
            (Self::Text, toml::Value::String(it)) => Some(Value::Text(it.clone())),
            (Self::Choice(all), toml::Value::String(it)) => {
                let is_one = all.iter().any(|one| one == it.as_str());
                is_one.then(|| Value::Text(it.clone()))
            }
            (Self::List, toml::Value::Array(all)) => {
                let texts = all.iter().map(|it| it.as_str().map(str::to_owned));
                texts.collect::<Option<_>>().map(Value::List)
            }
            (Self::Map { lists }, toml::Value::Table(all)) => {
                let inner = if *lists { Self::List } else { Self::Text };
                let read =
                    |(name, value): (&String, _)| Some((name.clone(), inner.read(value).ok()?));
                let all = all.iter().map(read);
                all.collect::<Option<_>>().map(Value::Map)
            }
            _ => None,
        };
        read.ok_or_else(|| format!("expected {}, found {value}", self.expected()))
    }

    fn expected(&self) -> String {
        match self {
            Self::Bool => "true or false".into(),
            Self::Integer { min, max } => format!("a whole number from {min} to {max}"),
            Self::Number { min, max } => format!("a number from {min} to {max}"),
            Self::Text => "a text in quotes".into(),
            Self::Choice(all) => {
                let all: Vec<String> = all.iter().map(|one| format!("\"{one}\"")).collect();
                format!("one of {}", all.join(", "))
            }
            Self::List => "a list of texts".into(),
            Self::Map { lists: false } => "names with a text in quotes each".into(),
            Self::Map { lists: true } => "names with a list of texts each".into(),
        }
    }

    /// The value the user means by what they typed. A list is not typed as one text.
    ///
    /// # Errors
    /// As [`Self::check`].
    pub fn parse(&self, text: &str) -> Result<Value, String> {
        let number = text.trim();
        let typed = match self {
            Self::Integer { .. } => number.parse::<i64>().ok().map(Into::into),
            Self::Number { .. } => number.parse::<f64>().ok().map(Into::into),
            _ => None,
        };
        self.read(&typed.unwrap_or_else(|| text.into()))
    }

    /// Whether a setting of this kind can have this value.
    ///
    /// # Errors
    /// What it can have instead, for the user.
    pub fn check(&self, value: &Value) -> Result<(), String> {
        match self.read(&written(value))? {
            read if read == *value => Ok(()),
            _ => Err(format!("expected {}", self.expected())),
        }
    }
}

/// A value as a file gives it.
fn written(value: &Value) -> toml::Value {
    match value.clone() {
        Value::Bool(it) => it.into(),
        Value::Integer(it) => it.into(),
        Value::Number(it) => it.into(),
        Value::Text(it) => it.into(),
        Value::List(it) => it.into(),
        Value::Map(all) => {
            let all = all
                .iter()
                .map(|(name, value)| (name.clone(), written(value)));
            toml::Value::Table(all.collect())
        }
    }
}

/// A setting, as the code that reads it declares it.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    /// Its name in the files, with the groups it is in: `editor.font_size`.
    pub key: SharedString,
    pub kind: Kind,
    /// Its value where no file gives it one.
    pub default: Value,
    /// What it does, for the user.
    pub description: SharedString,
    /// Whether a language can have its own value: see [`language_key`].
    pub per_language: bool,
}

/// The group of the values that are for one language.
const LANGUAGES: &str = "languages";

/// The key of the value the setting `key` has for `language`, a language's id:
/// `languages.rust.editor.tab_size`.
pub fn language_key(language: &str, key: &str) -> String {
    format!("{LANGUAGES}.{language}.{key}")
}

/// The other way round: what follows the language in a key of that group.
fn without_language(key: &str) -> Option<&str> {
    let key = key.strip_prefix(LANGUAGES)?.strip_prefix('.')?;
    key.split_once('.').map(|(_, key)| key)
}

/// Why a setting cannot be registered: a mistake of the code that declares it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegisterError {
    /// The key is taken, or is a group of settings, or is inside another setting.
    KeyTaken(SharedString),
    /// The default is not a value the setting can have.
    WrongDefault(SharedString),
}

/// Every setting there is, by key, and the plugins that brought some, by id.
#[derive(Clone, Debug, Default)]
pub struct SettingsRegistry(
    BTreeMap<SharedString, Setting>,
    BTreeMap<SharedString, SharedString>,
);

impl SettingsRegistry {
    /// Adds a setting.
    ///
    /// # Errors
    /// If its key or its default cannot be: see [`RegisterError`].
    pub fn register(&mut self, setting: Setting) -> Result<(), RegisterError> {
        let key = setting.key.clone();
        let is_inside = |it: &Setting| is_in_group(&key, &it.key);
        if self.get(&key).is_some() || self.is_group(&key) || self.all().any(is_inside) {
            return Err(RegisterError::KeyTaken(key));
        }
        if setting.kind.check(&setting.default).is_err() {
            return Err(RegisterError::WrongDefault(key));
        }
        self.0.insert(key, setting);
        Ok(())
    }

    /// The setting `key` is of, which can be a key of a language's own value.
    pub fn get(&self, key: &str) -> Option<&Setting> {
        let of_language = || self.0.get(without_language(key)?);
        let of_language = || of_language().filter(|it| it.per_language);
        self.0.get(key).or_else(of_language)
    }

    /// The settings, by key.
    pub fn all(&self) -> impl Iterator<Item = &Setting> {
        self.0.values()
    }

    /// Adds the settings of the plugin `id`, called `name`: all, or none if one cannot be. Each
    /// key starts with the id, as `acme.hello.check`.
    ///
    /// # Errors
    /// As [`Self::register`], for the first that cannot be.
    pub fn register_plugin(
        &mut self,
        id: &str,
        name: &str,
        settings: Vec<Setting>,
    ) -> Result<(), RegisterError> {
        let mut with = self.clone();
        with.unregister_plugin(id);
        for setting in settings {
            if !is_in_group(&setting.key, id) {
                return Err(RegisterError::KeyTaken(setting.key));
            }
            with.register(setting)?;
        }
        with.1.insert(id.to_owned().into(), name.to_owned().into());
        *self = with;
        Ok(())
    }

    /// Takes out the settings of the plugin `id`.
    pub fn unregister_plugin(&mut self, id: &str) {
        if self.1.remove(id).is_some() {
            self.0.retain(|key, _| !is_in_group(key, id));
        }
    }

    /// The id and the name of the plugin the setting `key` is of, if it is one's.
    pub fn plugin_of(&self, key: &str) -> Option<(&SharedString, &SharedString)> {
        self.1.iter().find(|(id, _)| is_in_group(key, id))
    }

    /// Whether the setting `key` is one that the plugin `id` added. Not if its settings could
    /// not be, as when the IDE has one called so.
    pub fn is_of_plugin(&self, key: &str, id: &str) -> bool {
        self.1.contains_key(id) && is_in_group(key, id) && self.get(key).is_some()
    }

    /// Whether `name`, a first name, is a group of the IDE's own settings.
    fn is_core_group(&self, name: &str) -> bool {
        let is_of_core = |it: &&Setting| self.plugin_of(&it.key).is_none();
        name == LANGUAGES
            || self
                .all()
                .filter(is_of_core)
                .any(|it| is_in_group(&it.key, name))
    }

    /// Whether `key` can be that of a setting of a plugin that is not there now, or of a group
    /// of its settings: its first two names are a plugin id, `publisher.name`, of no plugin that
    /// is there, and the first is not a group of the IDE's own. Its value is kept in the file
    /// for when the plugin comes back, and is not a mistake. With `group`, a key of one or two
    /// names can also be the start of one.
    pub(crate) fn is_of_absent_plugin(&self, key: &str, group: bool) -> bool {
        let names: Vec<_> = key.split('.').collect();
        let id = names.get(..2).map(|it| it.join("."));
        let is_absent = id.is_none_or(|id| !self.1.contains_key(id.as_str()));
        let long_enough = names.len() >= 3 || group;
        long_enough && is_absent && !self.is_core_group(names[0])
    }

    /// Whether there are settings in the group `name`.
    pub(crate) fn is_group(&self, name: &str) -> bool {
        let is_of_languages = name == LANGUAGES || is_in_group(name, LANGUAGES);
        if !is_of_languages {
            return self.all().any(|it| is_in_group(&it.key, name));
        }
        // Of any language: it may be one nobody brings yet.
        let mut all = self.all().filter(|it| it.per_language);
        without_language(name).is_none_or(|name| all.any(|it| is_in_group(&it.key, name)))
    }
}

/// Whether `key` is inside `group`, as `editor.font_size` is inside `editor`.
fn is_in_group(key: &str, group: &str) -> bool {
    key.strip_prefix(group)
        .is_some_and(|rest| rest.starts_with('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(key: &'static str, kind: Kind, default: Value) -> Setting {
        Setting {
            key: key.into(),
            kind,
            default,
            description: "".into(),
            per_language: false,
        }
    }

    #[test]
    fn a_key_is_one_setting_and_its_default_fits_it() {
        let mut registry = SettingsRegistry::default();
        let mut add = |key, kind, default| registry.register(setting(key, kind, default));
        let taken = |key: &'static str| Err(RegisterError::KeyTaken(key.into()));
        let size = Kind::Integer { min: 1, max: 16 };

        assert_eq!(add("a.size", size.clone(), Value::Integer(4)), Ok(()));
        assert_eq!(add("a.siz", Kind::Bool, Value::Bool(true)), Ok(()));
        assert_eq!(
            add("a.size", Kind::Bool, Value::Bool(true)),
            taken("a.size")
        );
        assert_eq!(add("a", Kind::Bool, Value::Bool(true)), taken("a"));
        assert_eq!(
            add("a.size.x", Kind::Bool, Value::Bool(true)),
            taken("a.size.x")
        );
        let wrong = Err(RegisterError::WrongDefault("b".into()));
        assert_eq!(add("b", size.clone(), Value::Integer(17)), wrong);
        assert_eq!(add("b", size, Value::Number(4.0)), wrong);
    }

    #[test]
    fn each_kind_takes_its_values_and_says_what_it_expected() {
        let read = |kind: &Kind, text: &str| {
            let table: toml::Table = format!("it = {text}").parse().unwrap();
            kind.read(&table["it"])
        };
        let number = Kind::Number { min: 0.5, max: 9.0 };
        let choice = Kind::Choice(vec!["spaces".into(), "tab".into()]);
        assert_eq!(read(&Kind::Bool, "true"), Ok(Value::Bool(true)));
        assert_eq!(read(&number, "3"), Ok(Value::Number(3.0)));
        assert_eq!(read(&number, "1.5"), Ok(Value::Number(1.5)));
        assert_eq!(read(&choice, "'tab'"), Ok(Value::Text("tab".into())));
        let list = Value::List(vec!["a".into(), "b".into()]);
        assert_eq!(read(&Kind::List, "['a', 'b']"), Ok(list));

        let wrong = |kind, text| read(kind, text).unwrap_err();
        assert_eq!(wrong(&Kind::Bool, "1"), "expected true or false, found 1");
        let expected = "expected a number from 0.5 to 9, found ";
        assert_eq!(wrong(&number, "10"), format!("{expected}10.0"));
        assert_eq!(wrong(&number, "nan"), format!("{expected}nan"));
        let expected = "expected one of \"spaces\", \"tab\", found \"tabs\"";
        assert_eq!(wrong(&choice, "'tabs'"), expected);
        let expected = "expected a list of texts, found [1]";
        assert_eq!(wrong(&Kind::List, "[1]"), expected);
    }
}
