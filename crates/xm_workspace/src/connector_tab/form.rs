//! What the form of a connector has, and the connector that it makes.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use xm_project::Connector;

/// What is written in the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Part {
    Name,
}

impl Part {
    pub const ALL: [Self; 1] = [Self::Name];
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Form {
    pub folder: Option<PathBuf>,
    /// As the file has them.
    pub agents: BTreeSet<String>,
    pub texts: HashMap<Part, String>,
}

impl Form {
    pub fn of(connector: &Connector) -> Self {
        Self {
            folder: connector.folder.clone(),
            agents: connector.agents.clone(),
            texts: [(Part::Name, connector.name.clone())].into(),
        }
    }

    pub fn text(&self, part: Part) -> &str {
        self.texts.get(&part).map_or("", |it| it.trim())
    }

    /// The connector that it makes of the one that `was`.
    ///
    /// # Errors
    /// Why there is none, for the user. Without the value of anything.
    pub fn connector(&self, was: &Connector) -> Result<Connector, String> {
        let connector = Connector {
            name: self.text(Part::Name).to_owned(),
            folder: self.folder.clone(),
            agents: self.agents.clone(),
            server: was.server.clone(),
        };
        connector.check()?;
        Ok(connector)
    }
}
