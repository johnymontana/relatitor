//! Resolve the engine's opening options and the limits shown in Operate
//! together, once for each handle (issue #391).

use std::env::{self, VarError};

use relate::{OpenMode, OpenOptions, PreviewFeature, PreviewFeatures};

use crate::session::{LimitChoices, OpenConfig, OpenLimit, OpenLimits, SessionError};

impl LimitChoices {
    /// Parse fields with the same grammar and bounds as the engine. Blank
    /// fields follow the environment and do not freeze today's resolved values.
    pub fn parse(
        graph: &str,
        depth: &str,
        expression: &str,
        workspace: &str,
    ) -> Result<Self, SessionError> {
        let parse = || -> Result<Self, relate::Error> {
            Ok(Self {
                graph_bytes: relate::logical_graph_size_limit_from_setting(Ok(graph.into()))?,
                traversal_depth: relate::max_traversal_depth_from_setting(Ok(depth.into()))?,
                expression_bytes: relate::expression_limit_from_setting(Ok(expression.into()))?,
                workspace_bytes: relate::workspace_limit_from_setting(Ok(workspace.into()))?,
            })
        };
        parse().map_err(|err| super::session_error(&err, None))
    }
}

pub(super) fn for_open(
    mode: OpenMode,
    config: OpenConfig,
) -> Result<(OpenOptions, OpenLimits), relate::Error> {
    resolve(mode, config, |name| env::var(name))
}

fn limit<T>(
    chosen: Option<T>,
    environment: impl FnOnce() -> Result<Option<T>, relate::Error>,
    default: T,
) -> Result<OpenLimit<T>, relate::Error> {
    if let Some(value) = chosen {
        return Ok(OpenLimit {
            value,
            from_environment: false,
        });
    }
    let setting = environment()?;
    Ok(OpenLimit {
        from_environment: setting.is_some(),
        value: setting.unwrap_or(default),
    })
}

fn resolve(
    mode: OpenMode,
    config: OpenConfig,
    mut read: impl FnMut(&str) -> Result<String, VarError>,
) -> Result<(OpenOptions, OpenLimits), relate::Error> {
    let choices = config.limits;
    let limits = OpenLimits {
        choices,
        graph_bytes: limit(
            choices.graph_bytes,
            || {
                relate::logical_graph_size_limit_from_setting(read(
                    "RELATE_LOGICAL_GRAPH_SIZE_LIMIT",
                ))
            },
            0,
        )?,
        traversal_depth: limit(
            choices.traversal_depth,
            || relate::max_traversal_depth_from_setting(read("RELATE_MAX_TRAVERSAL_DEPTH")),
            relate::MAX_TRAVERSAL_DEPTH,
        )?,
        expression_bytes: limit(
            choices.expression_bytes,
            || relate::expression_limit_from_setting(read("RELATE_EXPRESSION_MEMORY_LIMIT")),
            relate::EXPRESSION_BUDGET_BYTES,
        )?,
        workspace_bytes: limit(
            choices.workspace_bytes,
            || {
                relate::workspace_limit_from_setting(read(
                    "RELATE_CONCURRENT_LOGICAL_WORKSPACE_LIMIT",
                ))
            },
            0,
        )?,
    };
    let options = OpenOptions {
        safe_mode: config.safe_mode,
        preview: if config.ontology_preview {
            PreviewFeatures::none().with_feature(PreviewFeature::Ontology)
        } else {
            PreviewFeatures::none()
        },
        logical_graph_size_limit: Some(limits.graph_bytes.value),
        max_traversal_depth: Some(limits.traversal_depth.value),
        expression_memory_limit: Some(limits.expression_bytes.value),
        // Relate 1.6.0 represents an uncapped workspace with None and
        // rejects Some(0), unlike the graph and expression limits.
        concurrent_logical_workspace_limit: choices.workspace_bytes.or_else(|| {
            limits
                .workspace_bytes
                .from_environment
                .then_some(limits.workspace_bytes.value)
        }),
        ..OpenOptions::with_mode(mode)
    };
    Ok((options, limits))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::SessionKind;

    #[test]
    fn absent_or_blank_settings_use_the_engine_defaults() {
        let config = OpenConfig::new(SessionKind::Snapshot)
            .with_safe_mode(false)
            .with_ontology_preview(false);
        let (options, limits) = resolve(OpenMode::ReadOnly, config, |name| match name {
            "RELATE_EXPRESSION_MEMORY_LIMIT" => Ok("  ".into()),
            _ => Err(VarError::NotPresent),
        })
        .unwrap();
        assert!(!options.safe_mode);
        assert_eq!(options.preview, PreviewFeatures::none());
        assert_eq!(limits.graph_bytes.value, 0);
        assert_eq!(limits.traversal_depth.value, 500);
        assert_eq!(limits.expression_bytes.value, 256 << 20);
        assert_eq!(limits.workspace_bytes.value, 0);
        assert!(!limits.expression_bytes.from_environment);
        assert_eq!(options.logical_graph_size_limit, Some(0));
        assert_eq!(
            options.max_traversal_depth,
            Some(limits.traversal_depth.value)
        );
        assert_eq!(
            options.expression_memory_limit,
            Some(limits.expression_bytes.value)
        );
        assert_eq!(options.concurrent_logical_workspace_limit, None);
    }

    #[test]
    fn one_read_per_setting_supplies_both_the_engine_and_the_panel() {
        let config = OpenConfig::new(SessionKind::Live);
        let mut settings = std::collections::BTreeMap::from([
            ("RELATE_LOGICAL_GRAPH_SIZE_LIMIT", "1mib"),
            ("RELATE_MAX_TRAVERSAL_DEPTH", "500"),
            ("RELATE_EXPRESSION_MEMORY_LIMIT", "none"),
            ("RELATE_CONCURRENT_LOGICAL_WORKSPACE_LIMIT", "8192"),
        ]);
        let (options, limits) = resolve(OpenMode::Follow, config, |name| {
            Ok(settings.remove(name).expect("read once").to_owned())
        })
        .unwrap();
        assert!(settings.is_empty());
        assert_eq!(options.mode, OpenMode::Follow);
        assert!(options.safe_mode);
        assert_eq!(
            options.preview,
            PreviewFeatures::none().with_feature(PreviewFeature::Ontology)
        );
        assert_eq!(limits.graph_bytes.value, 1 << 20);
        assert!(limits.traversal_depth.from_environment);
        assert_eq!(limits.traversal_depth.value, 500);
        assert!(limits.expression_bytes.from_environment);
        assert_eq!(limits.expression_bytes.value, 0);
        assert_eq!(limits.workspace_bytes.value, 8192);
        assert_eq!(
            options.logical_graph_size_limit,
            Some(limits.graph_bytes.value)
        );
        assert_eq!(
            options.max_traversal_depth,
            Some(limits.traversal_depth.value)
        );
        assert_eq!(
            options.expression_memory_limit,
            Some(limits.expression_bytes.value)
        );
        assert_eq!(
            options.concurrent_logical_workspace_limit,
            Some(limits.workspace_bytes.value)
        );
    }

    #[test]
    fn a_bad_setting_fails_open_by_name() {
        let config = OpenConfig::new(SessionKind::Snapshot);
        let error = resolve(OpenMode::ReadOnly, config, |name| match name {
            "RELATE_MAX_TRAVERSAL_DEPTH" => Ok("invalid".into()),
            _ => Err(VarError::NotPresent),
        })
        .unwrap_err();
        assert!(error.to_string().contains("RELATE_MAX_TRAVERSAL_DEPTH"));
    }
}
