//! What can be chosen in a session, as its model or its mode: the options that the agent gives,
//! by the names it has for them, and what each is now.
//!
//! What there is, is what the agent said last, never what the user wished for. A change is a
//! request ([`Options::ask`]); until it is answered the option is as it was, and after it as the
//! answer says, which has all of the options again: another model may have other efforts. One that
//! only says that it was done, as those of the modes, is believed. What changed and the user did
//! not ask for is kept to be shown ([`Options::news`]), and so is what they asked for and did not
//! get ([`Options::refusal`]).
//!
//! The protocol has two forms, and an agent may give both while clients move from one to the other:
//! - Options (`configOptions`): lists of any kind, and switches, which an agent gives only to a
//!   client that says it can show them.
//! - Modes (`modes`): one list, which version 2 no longer has. It is shown as an option too, but
//!   not if one of the options is the mode. An agent that gives options and no mode among them has
//!   its modes shown beside them, where the protocol says that they should be ignored: the user
//!   sees in which mode it is. What is said of the mode in one form is taken for the other too.
//!
//! An option of a kind that is not known is left out, as the protocol says.

use std::collections::HashSet;

use serde_json::{Value, json};
use xm_process::rpc::ResponseError;

use crate::content::{HELD, take_list, take_text};

/// How many options are kept, and how much they may take in bytes. The rest are left out, which
/// is said.
const MAX_OPTIONS: usize = 50;
const MAX_SIZE: usize = 1024 * 1024;

/// What an option is asked for by.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum OptionId {
    /// Its name in the protocol.
    Config(String),
    /// The modes of a session, in the older form.
    Modes,
}

/// Something that can be chosen in a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionOption {
    pub id: OptionId,
    /// The agent's name for it. The older modes have none.
    pub name: Option<String>,
    pub description: Option<String>,
    /// Whether it is the mode of the session, as it says or as it has the values of the older
    /// modes. That may be what decides when the agent asks before it does something: the protocol
    /// has no word for that.
    pub is_mode: bool,
    /// Whether it is on or off: its values are then [`SessionOption::ON`] and
    /// [`SessionOption::OFF`].
    pub is_switch: bool,
    /// The id of the value it has. It may be none of [`Self::values`].
    pub current: String,
    pub values: Vec<OptionValue>,
    /// How many more values there are, for which there was no room.
    pub left_out: usize,
}

/// A value that an option can have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionValue {
    /// What it is asked for by. Unique in its option.
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// The name of the group it is in.
    pub group: Option<String>,
}

/// What the agent said of an option and the user did not ask for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionNews {
    pub id: OptionId,
    pub name: Option<String>,
    pub from: OptionValue,
    /// What it said that it was while something else was asked for, which it did then.
    pub meanwhile: Option<OptionValue>,
    /// What it is. `None` for a mode that the agent does not give any more.
    pub to: Option<OptionValue>,
}

/// What the user asked for and did not get.
#[derive(Clone, Debug, PartialEq)]
pub struct OptionRefusal {
    pub id: OptionId,
    pub name: Option<String>,
    pub value: OptionValue,
    /// Why, if the agent said it. Without this it answered as if it had been done.
    pub error: Option<ResponseError>,
}

/// The options of a session.
#[derive(Default)]
pub struct Options {
    config: Vec<SessionOption>,
    modes: Option<SessionOption>,
    is_cut: bool,
    /// How much the options take, as [`MAX_SIZE`] counts it.
    size: usize,
    /// What was asked for and is not answered, in order.
    asked: Vec<Asked>,
    /// The mode it said last that it took, which it may tell of after that.
    done: Option<String>,
    news: Vec<OptionNews>,
    refusal: Option<OptionRefusal>,
    revision: u64,
}

struct Asked {
    number: u64,
    id: OptionId,
    value: OptionValue,
    /// What the agent said meanwhile that it still was.
    still: Option<OptionValue>,
}

/// An option as it was before the agent said something.
#[derive(Clone)]
struct Was {
    id: OptionId,
    name: Option<String>,
    is_mode: bool,
    value: OptionValue,
}

impl SessionOption {
    /// The ids of the values of a switch.
    pub const ON: &str = "true";
    pub const OFF: &str = "false";

    /// The value it has now. One that is not among [`Self::values`] is named by its id.
    pub fn value(&self) -> OptionValue {
        let known = self.values.iter().find(|it| it.id == self.current);
        known
            .cloned()
            .unwrap_or_else(|| OptionValue::plain(&self.current))
    }

    /// Its value that is `said` in the other form: the one with that id, or with that name.
    fn same(&self, said: &OptionValue) -> Option<&OptionValue> {
        let named = |name: &str| self.values.iter().find(|it| it.name == name);
        let known = self.values.iter().find(|it| it.id == said.id);
        known.or_else(|| named(&said.name))
    }

    fn ids(&self) -> HashSet<&str> {
        self.values.iter().map(|it| &*it.id).collect()
    }

    /// Reads one, that takes no more than `room`.
    fn read(mut said: Value, room: &mut usize) -> Option<Self> {
        let id = take_text(&mut said, "id")?;
        let name = take_text(&mut said, "name").unwrap_or_else(|| id.clone());
        let description = take_text(&mut said, "description");
        let is_switch = said["type"] == "boolean";
        let (current, listed) = match said["type"].as_str()? {
            "boolean" => (said["currentValue"].as_bool()?.to_string(), Vec::new()),
            "select" => (
                take_text(&mut said, "currentValue")?,
                take_list(&mut said, "options").unwrap_or_default(),
            ),
            _ => return None,
        };
        let size = HELD + id.len() + name.len() + current.len();
        let size = size + description.as_ref().map_or(0, String::len);
        if take_room(room, size).is_none() {
            // Nothing after it either: that is how it is known.
            *room = 0;
            return None;
        }
        let mut option = Self {
            id: OptionId::Config(id),
            name: Some(name),
            description,
            is_mode: said["category"] == "mode",
            is_switch,
            current,
            values: Vec::new(),
            left_out: 0,
        };
        if is_switch {
            option.values = [Self::ON, Self::OFF].map(OptionValue::plain).into();
        }
        let mut ids = HashSet::new();
        for mut it in listed {
            match take_list(&mut it, "options") {
                Some(its) => {
                    let group = take_text(&mut it, "name");
                    for it in its {
                        option.add(it, "value", group.as_deref(), &mut ids, room);
                    }
                }
                None => option.add(it, "value", None, &mut ids, room),
            }
        }
        Some(option)
    }

    /// Reads the modes of the older form.
    fn read_modes(mut said: Value) -> Option<Self> {
        let mut modes = Self {
            id: OptionId::Modes,
            name: None,
            description: None,
            is_mode: true,
            is_switch: false,
            current: take_text(&mut said, "currentModeId")?,
            values: Vec::new(),
            left_out: 0,
        };
        let (mut ids, mut room) = (HashSet::new(), MAX_SIZE);
        for it in take_list(&mut said, "availableModes").unwrap_or_default() {
            modes.add(it, "id", None, &mut ids, &mut room);
        }
        Some(modes)
    }

    /// Adds a value that the agent gives, unless there is one with its id: that is the one that
    /// would be asked for.
    fn add(
        &mut self,
        mut said: Value,
        id: &str,
        group: Option<&str>,
        ids: &mut HashSet<String>,
        room: &mut usize,
    ) {
        let Some(id) = take_text(&mut said, id).filter(|it| ids.insert(it.clone())) else {
            return;
        };
        let value = OptionValue {
            name: take_text(&mut said, "name").unwrap_or_else(|| id.clone()),
            description: take_text(&mut said, "description"),
            group: group.map(str::to_string),
            id,
        };
        let more = [&value.description, &value.group].into_iter().flatten();
        let more = more.map(String::len).sum::<usize>();
        match take_room(room, HELD + value.id.len() + value.name.len() + more) {
            Some(()) => self.values.push(value),
            None => self.left_out += 1,
        }
    }
}

impl OptionValue {
    fn plain(id: &str) -> Self {
        Self {
            id: id.into(),
            name: id.into(),
            description: None,
            group: None,
        }
    }
}

fn take_room(room: &mut usize, size: usize) -> Option<()> {
    *room = room.checked_sub(size)?;
    Some(())
}

impl Options {
    /// Those there are, in the order of the agent, which has the more important ones first.
    pub fn iter(&self) -> impl Iterator<Item = &SessionOption> {
        let is_there = self.config.iter().any(|it| it.is_mode);
        let modes = self.modes.as_ref().filter(|_| !is_there);
        self.config.iter().chain(modes)
    }

    pub fn get(&self, id: &OptionId) -> Option<&SessionOption> {
        self.iter().find(|it| it.id == *id)
    }

    /// How much they take, more or less, but for what was asked for and what changed.
    pub(crate) fn size(&self) -> usize {
        // The mode can be another since they were read.
        let modes = self.config.iter().filter(|it| it.is_mode);
        self.size + modes.map(|it| it.current.len()).sum::<usize>()
    }

    /// Whether there are more, for which there was no room.
    pub fn is_cut(&self) -> bool {
        self.is_cut
    }

    /// Another one each time that something here changes, what was asked for too.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The value the user asked for last, while the agent has not answered.
    pub fn asked(&self, id: &OptionId) -> Option<&OptionValue> {
        let asked = self.asked.iter().rfind(|it| it.id == *id)?;
        Some(&asked.value)
    }

    /// What changed without having been asked for, since the user looked at it.
    pub fn news(&self) -> &[OptionNews] {
        &self.news
    }

    /// What the user asked for last, if they did not get it.
    pub fn refusal(&self) -> Option<&OptionRefusal> {
        self.refusal.as_ref()
    }

    /// The user has seen what changed.
    pub(crate) fn forget_news(&mut self) {
        (self.news, self.refusal) = (Vec::new(), None);
        self.revision += 1;
    }

    /// Takes what the answer to `session/new` says. It is said after what the agent said of the
    /// session before it answered, which is no news either.
    pub(crate) fn start(&mut self, answer: &mut Value) {
        if let Some(modes) = answer.get_mut("modes").map(Value::take) {
            self.modes = SessionOption::read_modes(modes).or(self.modes.take());
        }
        if let Some(listed) = take_list(answer, "configOptions") {
            self.read(listed);
        }
        self.join_modes();
        self.forget_news();
    }

    /// Takes an update of the agent's, if it is one of the options.
    pub(crate) fn hear(&mut self, update: &mut Value) -> bool {
        let is_modes = match update["sessionUpdate"].as_str() {
            Some("config_option_update") => false,
            Some("current_mode_update") => true,
            _ => return false,
        };
        self.revision += 1;
        let before = self.now();
        if is_modes {
            if let Some(current) = take_text(update, "currentModeId") {
                self.hear_mode(current);
                self.hear_still(&before);
            }
        } else if let Some(listed) = take_list(update, "configOptions") {
            self.read(listed);
            self.join_modes();
        }
        self.compare(before);
        true
    }

    /// The agent says in the older form which mode it is in. Some give the newer one too, and say
    /// it only so.
    fn hear_mode(&mut self, current: String) {
        let mut said = OptionValue::plain(&current);
        if let Some(modes) = &mut self.modes {
            modes.current = current;
            said = modes.value();
        }
        let Some(option) = self.config.iter_mut().find(|it| it.is_mode) else {
            return;
        };
        // Also one that is not among its values, which is shown by its id.
        option.current = option.same(&said).map_or(said.id, |it| it.id.clone());
    }

    /// Keeps that it said to be in the mode it was in, while another was asked for.
    fn hear_still(&mut self, before: &[Was]) {
        let done = self.done.take();
        let Some(is) = self
            .iter()
            .find(|it| it.is_mode)
            .map(|it| (it.id.clone(), it.value()))
        else {
            return;
        };
        let is_so = before
            .iter()
            .any(|it| it.id == is.0 && it.value.id == is.1.id);
        if is_so
            && done.as_ref() != Some(&is.1.id)
            && let Some(asked) = self
                .asked
                .iter_mut()
                .find(|it| it.id == is.0 && it.value.id != is.1.id)
        {
            asked.still = Some(is.1);
        }
    }

    /// Finds which option is the mode, if it does not say so, and has the older form say what the
    /// option does: it is what is shown when there is no such option any more.
    fn join_modes(&mut self) {
        let Some(modes) = &mut self.modes else {
            return;
        };
        if !self.config.iter().any(|it| it.is_mode) {
            let is_it = |it: &&mut SessionOption| {
                !it.is_switch && !it.values.is_empty() && it.ids() == modes.ids()
            };
            if let Some(option) = self.config.iter_mut().find(is_it) {
                option.is_mode = true;
            }
        }
        let option = self.config.iter().find(|it| it.is_mode);
        if let Some(same) = option.and_then(|it| modes.same(&it.value())) {
            modes.current = same.id.clone();
        }
    }

    /// The request, its method and parameters without the session, that asks for a value: one that
    /// the option has. `None` if there is nothing to ask for.
    pub(crate) fn ask(
        &mut self,
        id: &OptionId,
        value: &str,
        number: u64,
    ) -> Option<(&'static str, Value)> {
        let option = self.get(id)?;
        let asked = self.asked(id).map_or(&*option.current, |it| &*it.id);
        let chosen = option.values.iter().find(|it| it.id == value)?;
        if asked == value {
            return None;
        }
        let request = match id {
            OptionId::Modes => ("session/set_mode", json!({"modeId": value})),
            OptionId::Config(id) => (
                "session/set_config_option",
                match option.is_switch {
                    true => json!({"configId": id, "type": "boolean",
                        "value": value == SessionOption::ON}),
                    false => json!({"configId": id, "value": value}),
                },
            ),
        };
        let asked = Asked {
            number,
            id: id.clone(),
            value: chosen.clone(),
            still: None,
        };
        self.asked.push(asked);
        self.news.retain(|it| it.id != *id);
        self.refusal = None;
        self.revision += 1;
        Some(request)
    }

    /// Takes the answer to the request with this number.
    pub(crate) fn answered(&mut self, number: u64, answer: Result<Value, ResponseError>) {
        let Some(at) = self.asked.iter().position(|it| it.number == number) else {
            return;
        };
        self.revision += 1;
        let before = self.now();
        let is_done = answer.is_ok();
        let error = match answer {
            Ok(mut answer) => {
                let asked = &self.asked[at];
                let (id, value) = (asked.id.clone(), asked.value.id.clone());
                if let Some(listed) = take_list(&mut answer, "configOptions") {
                    self.read(listed);
                    self.join_modes();
                } else {
                    // It says only that it was done, and later than anything else.
                    self.done = Some(value.clone());
                    let mut all = self.config.iter_mut().chain(&mut self.modes);
                    if let Some(option) = all.find(|it| it.id == id) {
                        option.current = value;
                    }
                }
                None
            }
            Err(error) => Some(error),
        };
        self.compare(before.clone());
        let asked = self.asked.remove(at);
        let was = before.iter().find(|it| it.id == asked.id);
        if let Some((was, still)) = was.zip(asked.still).filter(|_| is_done)
            && !self.news.iter().any(|it| it.id == asked.id)
        {
            self.news.push(OptionNews {
                id: asked.id.clone(),
                name: was.name.clone(),
                from: was.value.clone(),
                meanwhile: Some(still),
                to: Some(asked.value.clone()),
            });
        }
        // Another that was asked for since will say what it is.
        if self.asked(&asked.id).is_some() {
            return;
        }
        let was = before.iter().find(|it| it.id == asked.id);
        let is = self.get(&asked.id);
        let is_as_before = was.map(|it| &it.value.id) == is.map(|it| &it.current);
        let is_it = is.is_some_and(|it| it.current == asked.value.id);
        if !is_it && (is_as_before || !is_done) {
            self.refusal = Some(OptionRefusal {
                name: was.and_then(|it| it.name.clone()),
                id: asked.id,
                value: asked.value,
                error,
            });
        }
    }

    /// Has these options in place of those there are.
    fn read(&mut self, listed: Vec<Value>) {
        let (mut ids, mut room) = (HashSet::new(), MAX_SIZE);
        let is_long = listed.len() > MAX_OPTIONS;
        let listed = listed.into_iter().take(MAX_OPTIONS);
        let options = listed.filter_map(|it| SessionOption::read(it, &mut room));
        self.config = options.filter(|it| ids.insert(it.id.clone())).collect();
        self.is_cut = is_long || room == 0;
        self.size = MAX_SIZE - room;
    }

    /// Each option as it is now, to be compared with what comes.
    fn now(&self) -> Vec<Was> {
        let all = self.iter().map(|it| Was {
            id: it.id.clone(),
            name: it.name.clone(),
            is_mode: it.is_mode,
            value: it.value(),
        });
        all.collect()
    }

    /// Keeps what is another than `before`, but for what was asked for.
    fn compare(&mut self, before: Vec<Was>) {
        for was in before {
            // The mode is the same one in either form.
            let mode = || self.iter().find(|it| was.is_mode && it.is_mode);
            let is = self.get(&was.id).or_else(mode);
            let (id, to) = match is {
                Some(is) => (is.id.clone(), Some(is.value())),
                None if was.is_mode => (was.id.clone(), None),
                // Another model may not have it.
                None => continue,
            };
            let is_same = |to: &OptionValue| {
                to.id == was.value.id || (id != was.id && to.name == was.value.name)
            };
            if to.as_ref().is_some_and(is_same) {
                continue;
            }
            // It may have changed before, or be again what it was.
            let old = self.news.iter().position(|it| it.id == was.id);
            let old = old.map(|at| self.news.remove(at));
            let mut asked = self.asked.iter();
            let is_asked = asked.any(|it| it.id == id && Some(&it.value.id) == to_id(&to));
            if is_asked && old.is_none() {
                continue;
            }
            let from = old.map_or_else(|| was.value.clone(), |it| it.from);
            if Some(&from.id) != to_id(&to) {
                self.news.push(OptionNews {
                    id,
                    name: was.name,
                    from,
                    meanwhile: is_asked.then_some(was.value),
                    to,
                });
            }
        }
        // A mode that was gone is there again.
        let mode = self.iter().find(|it| it.is_mode);
        if let Some((id, value)) = mode.map(|it| (it.id.clone(), it.value())) {
            self.news
                .retain(|it| it.to.is_some() || it.from.id != value.id);
            for gone in self.news.iter_mut().filter(|it| it.to.is_none()) {
                (gone.id, gone.to) = (id.clone(), Some(value.clone()));
            }
        }
    }
}

fn to_id(value: &Option<OptionValue>) -> Option<&String> {
    value.as_ref().map(|it| &it.id)
}
