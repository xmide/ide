//! The variables of the environment that move what an agent reads of the user (decision-155): its roles,
//! its instructions and its skills.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Each folder of the user's that a variable has the place of, with the name of that. What is in the
/// folder moves with it, and all else stays.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UserVariables(Vec<(String, String)>);

/// What the variables are set to in the environment of the agent, by name. Or why that is not known.
pub type SetVariables = Result<HashMap<String, OsString>, String>;

impl UserVariables {
    /// `all` are the folders, with `/` from that of the user, which is `~` itself, and the names.
    pub fn new(all: impl IntoIterator<Item = (String, String)>) -> Self {
        let own = |(folder, name): (String, String)| match &*folder {
            "~" => (String::new(), name),
            _ => (folder, name),
        };
        Self(all.into_iter().map(own).collect())
    }

    /// One that has the folder that `path` is in.
    pub fn beside(path: &str, name: &str) -> Self {
        let folder = path.rsplit_once('/').map_or("", |it| it.0);
        Self(vec![(folder.into(), name.into())])
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|it| &*it.1)
    }

    /// Where `path` of the user's is: in `home`, or where a variable moves it. If several are set that
    /// of the deepest folder counts, and one that is empty is as one that is not set.
    ///
    /// # Errors
    /// Why it is not known, for the user, with what is known of it.
    pub fn place(
        &self,
        path: &str,
        home: Option<&Path>,
        set: &SetVariables,
    ) -> Result<PathBuf, (PathBuf, String)> {
        let path = Path::new(path);
        let rest = |(folder, name): &'_ (String, String)| {
            let rest = path.strip_prefix(folder).ok()?;
            // The last name stays: a variable alone never says what is read.
            let is_in = rest.file_name().is_some();
            is_in.then(|| (rest.to_path_buf(), name.clone()))
        };
        let mut moved: Vec<_> = self.0.iter().filter_map(rest).collect();
        if !moved.is_empty() {
            let set = set.as_ref().map_err(|why| (path.into(), why.clone()))?;
            moved.sort_by_key(|(rest, _)| rest.components().count());
            let value = |name: &str| set.get(name).filter(|it| !it.is_empty());
            let first = moved.iter().find_map(|it| Some((it, value(&it.1)?)));
            if let Some(((rest, name), value)) = first {
                let place = Path::new(value).join(rest);
                return match place.is_absolute() {
                    true => Ok(place),
                    // The agent would start from where it runs, or fail: there is no one place. The value
                    // is not said, as the manifest can name any variable, and one can have a secret.
                    false => {
                        let place = Path::new(&format!("${name}")).join(rest);
                        Err((place, format!("{name} does not have a whole path")))
                    }
                };
            }
        }
        match home.filter(|it| it.is_absolute()) {
            Some(home) => Ok(home.join(path)),
            None => Err((path.into(), "the folder of the user is not known".into())),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_variable_moves_what_is_in_its_folder() {
        let all = [
            ("~", "ALL"),
            (".config", "CONFIG"),
            (".config/one", "ONE"),
            (".two/agents", "TWO"),
        ];
        let all = UserVariables::new(all.map(|(folder, name)| (folder.into(), name.into())));
        let place = |path: &str, set: &[(&str, &str)]| {
            let set = set.iter().map(|(name, to)| (name.to_string(), to.into()));
            let place = all.place(path, Some(Path::new("/home")), &Ok(set.collect()));
            place.map(|it| it.display().to_string())
        };
        let one = ".config/one/agents";
        for (path, set, expected) in [
            (one, &[][..], "/home/.config/one/agents"),
            (one, &[("ALL", "/a")], "/a/.config/one/agents"),
            (one, &[("ALL", "/a"), ("CONFIG", "/c")], "/c/one/agents"),
            (one, &[("CONFIG", "/c"), ("ONE", "/o")], "/o/agents"),
            (one, &[("CONFIG", "/c"), ("ONE", "")], "/c/one/agents"),
            // By whole names.
            (
                ".configs/agents",
                &[("CONFIG", "/c")],
                "/home/.configs/agents",
            ),
            // One that would have all of it moves nothing.
            (".two/agents", &[("TWO", "/t")], "/home/.two/agents"),
        ] {
            assert_eq!(place(path, set).as_deref(), Ok(expected), "{set:?}");
        }
        // One that counts and is wrong is not passed over.
        let (at, why) = place(one, &[("CONFIG", "/c"), ("ONE", "~/o")]).unwrap_err();
        assert_eq!(at, Path::new("$ONE/agents"));
        assert_eq!(why, "ONE does not have a whole path");
        assert_eq!(all.names().count(), 4);
    }
}
