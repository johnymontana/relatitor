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

    pub fn title(self) -> &'static str {
        match self {
            Self::Heading(section) => section.title(),
            Self::EngineSettings => "Engine settings",
        }
    }

    fn browse_visible(self) -> bool {
        matches!(self, Self::Heading(_))
    }

    pub fn matching(query: &str) -> impl Iterator<Item = Self> + use<> {
        let query = query.trim().to_ascii_lowercase();
        Section::ALL
            .into_iter()
            .flat_map(Section::targets)
            .copied()
            .filter(move |target| {
                if query.is_empty() {
                    target.browse_visible()
                } else {
                    target.title().to_ascii_lowercase().contains(&query)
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

    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|section| *section == self)
            .unwrap()
    }

    fn targets(self) -> &'static [Target] {
        use Target::{EngineSettings, Heading};
        match self {
            Self::Serve => &[Heading(Self::Serve)],
            Self::BackUp => &[Heading(Self::BackUp)],
            Self::Sync => &[Heading(Self::Sync)],
            Self::Import => &[Heading(Self::Import)],
            Self::Extensions => &[Heading(Self::Extensions)],
            Self::Limits => &[Heading(Self::Limits), EngineSettings],
        }
    }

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
            assert_eq!(section.index(), index);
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
        assert_eq!(
            Target::matching("i")
                .filter(|target| target.section() == Section::Limits)
                .collect::<Vec<_>>(),
            [Target::Heading(Section::Limits), Target::EngineSettings,]
        );
        assert_eq!(Target::EngineSettings.section(), Section::Limits);
        assert_eq!(Target::matching("no such section").next(), None);
    }
}
