//! The skills that an agent finds by itself: those of the user, and those in each root of the
//! project (decision-153). A skill is a folder with a `SKILL.md` and whatever it needs beside that.
//! The file is as that of a role in Markdown, so it is read as one ([`RoleList`]), with the same
//! limits: it runs nothing and writes nothing, and in a project no link is followed out of it.
//!
//! Only the folders that the plugin names are looked in, and of each skill only its file and the
//! names of what is beside it. An agent may have more: in the folders above the project, of plugins,
//! and its own.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::role::{
    Role, RoleDoubt, RoleFolder, RoleFormat, RoleId, RoleKeys, RoleList, RoleRules, RoleUse,
};
use crate::user_variables::{SetVariables, UserVariables};

/// Where the skills of an agent are, as its plugin says: folders with `/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillRules {
    /// Those in the user's folder. In each list the first goes first, if [`Self::is_order_known`].
    pub user: Vec<String>,
    /// The variables that move them, if they are set.
    pub user_variables: UserVariables,
    pub project: Vec<String>,
    /// What the agent knows one by. Its path is the name of its folder.
    pub id: RoleId,
    /// Which counts where the user and the project have one with the same id, if that is known.
    pub first: Option<SkillFirst>,
    /// Whether it is known which folder of a list goes before which.
    pub is_order_known: bool,
    /// Where the agent looks too, in words for the user: folders that cannot be named, so there may
    /// be a skill in them that none of these is.
    pub others: Option<String>,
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
    is_order_known: bool,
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
    /// Looks in the folders of the user, in `home` or where [`SkillRules::user_variables`] move them, by
    /// what they are `set` to, and in those of the `roots` of the project. What did not change since the
    /// look `before` is not read again. It waits for the disk: never on the UI thread.
    pub fn look(
        rules: &SkillRules,
        home: Option<&Path>,
        set: &SetVariables,
        roots: &[PathBuf],
        before: Option<&Self>,
    ) -> Self {
        let as_roles = RoleRules {
            format: RoleFormat::Markdown,
            user: None,
            user_variables: UserVariables::default(),
            project: rules.project.clone(),
            has_subfolders: false,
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
        let mut user = Vec::new();
        for path in &rules.user {
            let place = rules.user_variables.place(path, home, set);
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
            is_order_known: rules.is_order_known,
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
        let mut same: HashMap<&str, Vec<(&RoleFolder, &Path)>> = HashMap::new();
        for (folder, skill, _) in &all {
            if let Some(id) = &skill.id {
                same.entry(id).or_default().push((folder, &skill.path));
            }
        }
        let its = all.into_iter().map(|(folder, skill, its)| {
            let others = skill.id.as_ref().and_then(|id| same.get(&**id));
            let others = others.into_iter().flatten().filter(|it| it.1 != skill.path);
            let its = its.map(|its| self.use_of(folder, skill, its, &others.collect::<Vec<_>>()));
            (folder, skill, its)
        });
        its.collect()
    }

    /// Whether `skill` counts, which does or not by the order of the folders. `others` have its id.
    fn use_of(
        &self,
        folder: &RoleFolder,
        skill: &Role,
        by_order: RoleUse,
        others: &[&(&RoleFolder, &Path)],
    ) -> SkillUse {
        let is_own = |it: &RoleFolder| it.root.is_none();
        let first = match self.first {
            Some(SkillFirst::Both) => {
                return match others.first() {
                    Some(other) => SkillUse::Both(other.1.to_path_buf()),
                    None => SkillUse::Ordered(RoleUse::Used),
                };
            }
            Some(first) => Some(first == SkillFirst::User),
            None => None,
        };
        // One in the place that goes first is before all of the other, whatever the order there.
        let is_before = |it: &RoleFolder| is_own(it) != is_own(folder) && first == Some(is_own(it));
        if others.iter().any(|it| is_before(it.0)) {
            return SkillUse::Ordered(by_order);
        }
        // Whether one there could go before this one, and it is not known.
        let may_be = |it: &RoleFolder| match is_own(it) == is_own(folder) {
            true => !self.is_order_known && it.path != folder.path,
            false => first.is_none(),
        };
        // That one of the project which cannot be read may go before is not lost over another of the
        // user's.
        let is_doubted = matches!(
            by_order,
            RoleUse::Unclear(RoleDoubt::Wrong(_) | RoleDoubt::NotWhole(_))
        );
        let counts = |it: &RoleFolder| !is_doubted || is_own(it) != is_own(folder);
        let mut others = others.iter().filter(|it| may_be(it.0) && counts(it.0));
        if let Some(other) = others.next() {
            return SkillUse::NotKnown(other.1.to_path_buf());
        }
        if by_order != RoleUse::Used {
            return SkillUse::Ordered(by_order);
        }
        // One that cannot be read may be the same, and go first. For one of the user, the project was
        // asked about with the order.
        let is_near = |it: &&RoleFolder| is_own(it) || it.root == folder.root;
        let is_other = |it: &&RoleFolder| it.real.is_none() || it.real != folder.real;
        let all = self.folders().iter().filter(is_near).filter(is_other);
        let mut all = all.filter(|it| may_be(it));
        let doubt = all.find_map(|it| it.doubt(skill.id.as_ref()?));
        SkillUse::Ordered(doubt.map_or(by_order, RoleUse::Unclear))
    }
}
