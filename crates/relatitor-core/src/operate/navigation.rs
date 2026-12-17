//! The Operate sections in display order, shared by direct navigation and search.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Serve,
    BackUp,
    Sync,
    Import,
    Extensions,
    Limits,
}

/// A match can be the settings list within Limits, below its opening controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Heading(Section),
    EngineSettings,
}

impl Target {
    pub fn section(self) -> Section {
        match self {
            Self::Heading(section) => section,
            Self::EngineSettings => Section::Limits,
        }
    }

    /// Keep one result per section, including when a subheading matches.
    pub fn matching(query: &str) -> impl Iterator<Item = Self> + use<> {
        let query = query.trim().to_ascii_lowercase();
        Section::ALL.into_iter().filter_map(move |section| {
            if section.title().to_ascii_lowercase().contains(&query) {
                Some(Self::Heading(section))
            } else if section == Section::Limits && "engine settings".contains(&query) {
                Some(Self::EngineSettings)
            } else {
                None
            }
        })
    }
}

impl Section {
    pub const ALL: [Self; 6] = [
        Self::Serve,
        Self::BackUp,
        Self::Sync,
        Self::Import,
        Self::Extensions,
        Self::Limits,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Serve => "Serve",
            Self::BackUp => "Back up",
            Self::Sync => "Sync",
            Self::Import => "Import",
            Self::Extensions => "Extensions",
            Self::Limits => "Limits",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::BackUp => "Back up and convert",
            Self::Sync => "Sync with Neo4j or Aura",
            Self::Import => "Import CSV or Parquet",
            Self::Limits => "Limits and durability",
            _ => self.label(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operate_navigation_finds_each_section_and_its_subtasks_in_display_order() {
        assert_eq!(
            Target::matching(" ").collect::<Vec<_>>(),
            Section::ALL.map(Target::Heading)
        );
        for (index, section) in Section::ALL.into_iter().enumerate() {
            assert_eq!(section as usize, index);
            assert_eq!(
                Target::matching(section.label()).next(),
                Some(Target::Heading(section))
            );
        }
        for (query, section) in [
            (" csv ", Section::Import),
            ("CONVERT", Section::BackUp),
            ("Aura", Section::Sync),
        ] {
            assert_eq!(
                Target::matching(query).collect::<Vec<_>>(),
                [Target::Heading(section)]
            );
        }
        for query in ["engine settings", " SETT "] {
            assert_eq!(
                Target::matching(query).collect::<Vec<_>>(),
                [Target::EngineSettings]
            );
        }
        assert_eq!(Target::EngineSettings.section(), Section::Limits);
        assert_eq!(Target::matching("no such section").next(), None);
    }
}
