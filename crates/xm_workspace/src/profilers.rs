//! Who records profiles (decision-92), and those being recorded. A provider, such as a plugin,
//! registers its profilers for the kinds of project whose run configurations it records; Run:
//! Profile... lists those configurations. The one chosen is recorded in a tab of its own (see
//! `profile_tab.rs`), and shown there when the provider says what it found.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext, Context, Global, SharedString, WeakEntity, Window};
use xm_profile::Profile;

use crate::custom_editors::CustomEditorView;
use crate::profile_tab::ProfileTab;
use crate::run_before::ThenDo;
use crate::{
    CommandPalette, DuplicateId, Notification, NotificationLevel, PaletteEvent, RunChoice,
    RunConfiguration, RunConfigurations, Workspace, notify,
};

/// Names a profile that a provider was asked for. Never used again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ProfileId(pub u64);

/// What a profiler measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileMeasure {
    /// Where the time goes.
    Cpu,
    /// Where memory is taken.
    Memory,
}

/// A way a provider has to record a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profiler {
    /// Unique in its provider.
    pub id: String,
    /// What the user reads.
    pub name: String,
    /// The ids of the provider's project kinds whose run configurations it records.
    pub kinds: Vec<String>,
    pub measures: Vec<ProfileMeasure>,
}

/// What a provider of profiles is asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileRequest {
    /// To record the program of a run configuration of the project at `root`. What comes of it
    /// is always told, once, with [`finish_profile`].
    Start {
        profile: ProfileId,
        /// The id of one of its profilers, and one of the things that one measures.
        profiler: String,
        measure: ProfileMeasure,
        root: PathBuf,
        configuration: Box<RunConfiguration>,
    },
    /// To record no more, and tell what was recorded until now.
    Stop(ProfileId),
}

type Ask = Rc<dyn Fn(ProfileRequest, &mut App)>;

struct Provider {
    owner: Arc<str>,
    profilers: Vec<Profiler>,
    ask: Ask,
}

/// The providers of profiles, and the profiles they are recording.
#[derive(Default)]
pub struct Profilers {
    providers: Vec<Provider>,
    asked: u64,
    /// By who records each, with the tab it is for.
    recording: Vec<(ProfileId, Arc<str>, WeakEntity<ProfileTab>)>,
}

impl Global for Profilers {}

impl Profilers {
    /// Makes `owner` a provider of profiles, with `profilers`: `ask` puts a request to it, and
    /// must not wait for the answer. An owner is a provider once.
    pub fn register(
        &mut self,
        owner: &str,
        profilers: Vec<Profiler>,
        ask: impl Fn(ProfileRequest, &mut App) + 'static,
    ) -> Result<(), DuplicateId> {
        if self.providers.iter().any(|it| &*it.owner == owner) {
            return Err(DuplicateId(owner.to_string().into()));
        }
        self.providers.push(Provider {
            owner: owner.into(),
            profilers,
            ask: Rc::new(ask),
        });
        Ok(())
    }

    /// `owner` no longer records anything, as when a plugin is unloaded. It has told what came
    /// of its profiles. Returns whether it was a provider.
    pub fn unregister_owner(&mut self, owner: &str) -> bool {
        let before = self.providers.len();
        self.providers.retain(|it| &*it.owner != owner);
        self.providers.len() != before
    }
}

/// `owner` tells what came of a profile it was asked for: what was recorded, or why there is
/// nothing, for the user. Dropped if it was not asked for it, or its tab was closed.
pub fn finish_profile(
    owner: &str,
    profile: ProfileId,
    result: Result<Profile, String>,
    cx: &mut App,
) {
    let recording = &mut cx.default_global::<Profilers>().recording;
    let its = |(id, by, _): &(ProfileId, Arc<str>, _)| *id == profile && **by == *owner;
    let Some(at) = recording.iter().position(its) else {
        return;
    };
    let (_, _, tab) = recording.remove(at);
    let _ = tab.update(cx, |tab, cx| tab.finish(result, cx));
}

/// Asks who records `profile` to stop. Nothing if it is over.
pub(crate) fn stop_profile(profile: ProfileId, cx: &mut App) {
    let all = cx.default_global::<Profilers>();
    let mut recording = all.recording.iter();
    let Some((_, owner, _)) = recording.find(|(id, ..)| *id == profile) else {
        return;
    };
    let provider = all.providers.iter().find(|it| it.owner == *owner);
    if let Some(ask) = provider.map(|it| it.ask.clone()) {
        ask(ProfileRequest::Stop(profile), cx);
    }
}

/// Something that can be recorded, as the user chooses it.
#[derive(Clone)]
pub(crate) struct ProfileChoice {
    /// What the user reads.
    name: String,
    /// What the tab is called.
    title: String,
    owner: Arc<str>,
    profiler: String,
    measure: ProfileMeasure,
    root: PathBuf,
    configuration: RunConfiguration,
    /// Who found the configuration, which the provider of the profiler may not be.
    found_by: String,
}

impl Workspace {
    /// The run configurations that can be recorded, each with everything that can be measured
    /// of it.
    fn profile_choices(&self, cx: &App) -> Vec<ProfileChoice> {
        let Some(all) = cx.try_global::<Profilers>() else {
            return Vec::new();
        };
        if all.providers.is_empty() {
            return Vec::new();
        }
        let runs = cx.try_global::<RunConfigurations>();
        let mut choices = Vec::new();
        for (choice, label) in self.run_choices(cx) {
            let RunChoice::Configuration { owner, root, id } = choice else {
                continue;
            };
            let said = runs.and_then(|all| all.of(&owner, &root));
            let mut said = said.unwrap_or_default().iter();
            let Some(configuration) = said.find(|it| it.id == id) else {
                continue;
            };
            let profilers = self.profilers_of(&root, all);
            for &(provider, profiler) in &profilers {
                for measure in &profiler.measures {
                    let measured = match measure {
                        ProfileMeasure::Cpu => "CPU",
                        ProfileMeasure::Memory => "Memory",
                    };
                    let title = format!("{label}: {measured}");
                    let name = match profilers.len() {
                        1 => title.clone(),
                        _ => format!("{title} ({})", profiler.name),
                    };
                    choices.push(ProfileChoice {
                        name,
                        title,
                        owner: provider.clone(),
                        profiler: profiler.id.clone(),
                        measure: *measure,
                        root: root.clone(),
                        configuration: configuration.clone(),
                        found_by: owner.clone(),
                    });
                }
            }
        }
        choices
    }

    /// The profilers of the kinds of project `root` is, with who has each.
    fn profilers_of<'a>(
        &self,
        root: &Path,
        all: &'a Profilers,
    ) -> Vec<(&'a Arc<str>, &'a Profiler)> {
        let mut found = Vec::new();
        for provider in &all.providers {
            let is_its = |kind: &String| self.has_project(&provider.owner, kind, root);
            let its = provider.profilers.iter();
            let its = its.filter(|profiler| profiler.kinds.iter().any(is_its));
            found.extend(its.map(|profiler| (&provider.owner, profiler)));
        }
        found
    }

    /// Whether there is something that can be recorded.
    pub(crate) fn can_profile(&self, cx: &App) -> bool {
        let Some(all) = cx.try_global::<Profilers>() else {
            return false;
        };
        let runs = cx.try_global::<RunConfigurations>();
        // Asked each time that the window is drawn: the list itself is made when it is shown.
        self.run_roots().any(|(owner, root)| {
            let said = runs.and_then(|runs| runs.of(owner, root));
            said.is_some_and(|said| !said.is_empty()) && !self.profilers_of(root, all).is_empty()
        })
    }

    /// Run: Profile...: what can be recorded is listed, for the user to choose.
    pub(crate) fn pick_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choices = self.profile_choices(cx);
        if choices.is_empty() {
            return;
        }
        let item = |(index, choice): (usize, &ProfileChoice)| {
            let name = SharedString::from(choice.name.clone());
            (index.to_string().into(), name)
        };
        let items: Vec<(SharedString, SharedString)> =
            choices.iter().enumerate().map(item).collect();
        self.file_finder = None;
        let picker =
            cx.new(|cx| CommandPalette::pick(items, "Profile which configuration", window, cx));
        let subscription = cx.subscribe_in(
            &picker,
            window,
            move |this, _, event: &PaletteEvent, window, cx| {
                this.close_command_palette(window, cx);
                let PaletteEvent::Confirmed(id) = event else {
                    return;
                };
                let chosen = id.parse().ok().and_then(|it: usize| choices.get(it));
                if let Some(choice) = chosen {
                    this.start_profile(choice.clone(), window, cx);
                }
            },
        );
        self.command_palette = Some((picker, subscription));
        cx.notify();
    }

    /// Has `choice` recorded, in a new tab, after what runs before its configuration.
    fn start_profile(
        &mut self,
        choice: ProfileChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (owner, root) = (choice.found_by.clone(), choice.root.clone());
        let id = choice.configuration.id.clone();
        let then = ThenDo::Profile(Box::new(choice.clone()));
        match self.start_before(&owner, &root, &id, then, cx) {
            None => self.start_profile_alone(choice, window, cx),
            Some(true) => {}
            Some(false) => {
                let label = &choice.configuration.label;
                let text = format!("{label} is already waiting for what runs before it.");
                let told = Notification::new(NotificationLevel::Warning, "Profile", text);
                notify(told, cx);
            }
        }
    }

    /// What runs before the configuration of `choice` has ended: it is recorded as it is said
    /// now, if it still is.
    pub(crate) fn start_profile_after(
        &mut self,
        mut choice: ProfileChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let all = cx.try_global::<RunConfigurations>();
        let said = all.and_then(|all| all.of(&choice.found_by, &choice.root));
        let mut said = said.unwrap_or_default().iter();
        let now = said.find(|it| it.id == choice.configuration.id).cloned();
        let label = &choice.configuration.label;
        let providers = &cx.default_global::<Profilers>().providers;
        let why = match now {
            None => Some(format!("{label} was not profiled: it is no longer there.")),
            _ if providers.iter().all(|it| it.owner != choice.owner) => {
                Some(format!("{label} was not profiled: its profiler is gone."))
            }
            Some(now) => {
                choice.configuration = now;
                None
            }
        };
        match why {
            Some(why) => {
                let told = Notification::new(NotificationLevel::Warning, "Profile", why);
                notify(told, cx);
            }
            None => self.start_profile_alone(choice, window, cx),
        }
    }

    /// [`Self::start_profile`], without what runs before it.
    fn start_profile_alone(
        &mut self,
        choice: ProfileChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let all = cx.default_global::<Profilers>();
        let provider = all.providers.iter().find(|it| it.owner == choice.owner);
        // It may have gone while the user was choosing.
        let Some(ask) = provider.map(|it| it.ask.clone()) else {
            return;
        };
        all.asked += 1;
        let profile = ProfileId(all.asked);
        let (workspace, root) = (cx.weak_entity(), choice.root.clone());
        let tab = cx.new(|cx| ProfileTab::new(profile, workspace, root, cx));
        let recording = &mut cx.default_global::<Profilers>().recording;
        recording.push((profile, choice.owner, tab.downgrade()));
        let title = format!("Profile: {}", choice.title);
        self.open_view_tab(title, CustomEditorView::new(tab, cx), window, cx);
        let request = ProfileRequest::Start {
            profile,
            profiler: choice.profiler,
            measure: choice.measure,
            root: choice.root,
            configuration: Box::new(choice.configuration),
        };
        // Once the workspace can be read.
        cx.defer(move |cx| ask(request, cx));
    }
}
