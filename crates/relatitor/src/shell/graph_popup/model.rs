//! A popup's offered actions and their payloads are shared across renderers.
use relatitor_core::edit::canvas::ConnectionDraft;
use relatitor_core::graph::{
    Point,
    bridge::{Popup, PopupField, PopupItem, PopupKind},
};
use std::collections::BTreeMap;

pub(in crate::shell) fn item(action: &str, label: &str) -> PopupItem {
    PopupItem {
        action: action.into(),
        label: label.into(),
        enabled: true,
    }
}

pub(in crate::shell) fn field(label: &str, value: &str) -> PopupField {
    PopupField {
        label: label.into(),
        value: value.into(),
    }
}

pub(super) const LABELS: &str = "Labels, separated by commas";
pub(super) const JSON: &str = "Properties (JSON object)";

pub(in crate::shell) struct CreateInputs {
    pub(in crate::shell) revision: u64,
    pub(in crate::shell) at: Point,
    pub(in crate::shell) labels: String,
    pub(in crate::shell) properties: String,
}

pub(in crate::shell) fn node_fields(labels: &str, properties: &str) -> [PopupField; 2] {
    [field(LABELS, labels), field(JSON, properties)]
}

impl CreateInputs {
    pub(super) fn popup(&self, page: bool) -> Popup {
        Popup {
            id: 0,
            at: self.at,
            title: "Create node".into(),
            kind: PopupKind::Editor,
            fields: if page {
                node_fields(&self.labels, &self.properties).into()
            } else {
                Vec::new()
            },
            items: if page {
                vec![item("graph.stage", "Stage"), item("graph.cancel", "Cancel")]
            } else {
                Vec::new()
            },
        }
    }
}

pub(in crate::shell) enum CanvasEditor {
    Create(CreateInputs),
    Fields { popup: Popup, revision: u64 },
}

pub(super) enum Layout {
    Standard,
    Create(CreateInputs),
    TypeChoices {
        choices: BTreeMap<String, String>,
        draft: ConnectionDraft,
    },
}

impl Layout {
    pub(super) fn type_choices(
        at: Point,
        names: Vec<String>,
        draft: ConnectionDraft,
    ) -> (Popup, Self) {
        let mut choices = BTreeMap::new();
        let items = names
            .into_iter()
            .enumerate()
            .map(|(index, name)| {
                let choice = item(&format!("graph.type.{index}"), &name);
                choices.insert(choice.action.clone(), name);
                choice
            })
            .collect();
        (
            Popup {
                id: 0,
                at,
                kind: PopupKind::Menu,
                title: "Connect nodes".into(),
                fields: Vec::new(),
                items,
            },
            Self::TypeChoices { choices, draft },
        )
    }
}
