//! The skills that an agent finds by itself: those of the user, and those in each root of the
//! project (decision-153). A skill is a folder with a `SKILL.md` and whatever it needs beside that.
//! The file is as that of a role in Markdown, so it is read as one ([`RoleList`]), with the same
//! limits: it runs nothing and writes nothing, and in a project no link is followed out of it.
//!
//! Only the folders that the plugin names are looked in, and of each skill only its file and the
//! names of what is beside it. An agent may have more: in the folders above the project, of plugins,
//! and its own.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::role::{
    Role, RoleFolder, RoleFormat, RoleId, RoleKeys, RoleList, RoleRules, RoleUse, place_among,
};

/// Where the skills of an agent are, as its plugin says: folders with `/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillRules {
    /// Those in the user's folder. In each list the first goes first.
    pub user: Vec<String>,
    /// The variable that has the folder of the first of `user`, if it is set. It moves those in that
    /// folder and no other.
    pub user_variable: Option<String>,
    pub project: Vec<String>,
    /// What the agent knows one by. Its path is the name of its folder.
    pub id: RoleId,
    /// Which counts where the user and the project have one with the same id, if that is known.
    pub first: Option<SkillFirst>,
    /// What the user writes in a chat to have one used, with `{id}` for its id, if the agent has it.
    pub command: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkillFirst {
    User,
    Project,
    /// The agent has all with the same id.
    Both,
}

/// The skills found in a look.
#[derive(Clone, Debug, PartialEq)]
pub struct SkillList {
    found: RoleList,
    first: Option<SkillFirst>,
    beside: HashMap<PathBuf, SkillBeside>,
}

/// What is in the folder of a skill beside its file. It is only known by name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillBeside {
    /// The first of them, of `count`.
    pub names: Vec<String>,
    pub count: usize,
}

/// Whether a skill counts, of those that are listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkillUse {
    /// By the order of the folders, as with roles.
    Ordered(RoleUse),
    /// The agent has this one too, which has the same id.
    Both(PathBuf),
    /// This one has the same id, and which goes first is not known.
    NotKnown(PathBuf),
}

impl SkillList {
    /// Looks in the folders of the user, in `home` or where `variable` moves them, and in those of
    /// the `roots` of the project. `variable` is the value of [`SkillRules::user_variable`] in the
    /// environment of the agent, or why that is not known. What did not change since the look
    /// `before` is not read again. It waits for the disk: never on the UI thread.
    pub fn look(
        rules: &SkillRules,
        home: Option<&Path>,
        variable: &Result<Option<OsString>, String>,
        roots: &[PathBuf],
        before: Option<&Self>,
    ) -> Self {
        let as_roles = RoleRules {
            format: RoleFormat::Markdown,
            user: None,
            user_variable: None,
            project: rules.project.clone(),
            id: rules.id,
            name_key: Some("name".into()),
            instructions_key: None,
            keys: RoleKeys::default(),
            new: Vec::new(),
            path_separator: "/".into(),
            endings: Vec::new(),
            is_user_first: rules.first == Some(SkillFirst::User),
            session_option: None,
        };
        let name = rules.user_variable.as_deref();
        let mut user = Vec::new();
        for path in &rules.user {
            let place = place_among(path, &rules.user, home, name, variable);
            // The variable can lead to another of them.
            if !user.contains(&place) {
                user.push(place);
            }
        }
        let mut beside = HashMap::new();
        let before = before.map(|it| &it.found);
        Self {
            found: RoleList::look_in(&as_roles, user, roots, before, Some(&mut beside)),
            first: rules.first,
            beside,
        }
    }

    /// All that were looked in, the user's first. What is in one is a skill, or wrong.
    pub fn folders(&self) -> &[RoleFolder] {
        &self.found.folders
    }

    /// What is beside the file of `skill`. `None` if there is no file, so nothing to open.
    pub fn beside(&self, skill: &Role) -> Option<&SkillBeside> {
        self.beside.get(&skill.path)
    }

    /// The skills an agent has that works in `root`, or in no project, each with whether it counts.
    /// See [`RoleList::of_root`].
    pub fn of_root<'a>(
        &'a self,
        root: Option<&Path>,
    ) -> Vec<(&'a RoleFolder, &'a Role, Option<SkillUse>)> {
        let all = self.found.of_root(root);
        let mut same: HashMap<&str, Vec<(bool, &Path)>> = HashMap::new();
        for (folder, skill, _) in &all {
            if let Some(id) = &skill.id {
                let its = (folder.root.is_none(), &*skill.path);
                same.entry(id).or_default().push(its);
            }
        }
        let its = all.into_iter().map(|(folder, skill, its)| {
            let others = skill.id.as_ref().and_then(|id| same.get(&**id));
            let mut others = others.into_iter().flatten().filter(|it| it.1 != skill.path);
            let its = its.map(|its| match self.first {
                Some(SkillFirst::User | SkillFirst::Project) => SkillUse::Ordered(its),
                Some(SkillFirst::Both) => match others.next() {
                    Some(other) => SkillUse::Both(other.1.to_path_buf()),
                    None => SkillUse::Ordered(RoleUse::Used),
                },
                None => match others.find(|it| it.0 != folder.root.is_none()) {
                    Some(other) => SkillUse::NotKnown(other.1.to_path_buf()),
                    // One of the user that cannot be read may be the same, and go first.
                    None if its == RoleUse::Used && folder.root.is_some() => {
                        let mut own = self.folders().iter().filter(|it| it.root.is_none());
                        let doubt = own.find_map(|it| it.doubt(skill.id.as_ref()?));
                        SkillUse::Ordered(doubt.map_or(its, RoleUse::Unclear))
                    }
                    None => SkillUse::Ordered(its),
                },
            });
            (folder, skill, its)
        });
        its.collect()
    }
}
