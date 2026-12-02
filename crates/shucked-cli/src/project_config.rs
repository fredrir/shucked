#[cfg(not(test))]
pub(crate) use shucked_config::load_project_config;

// Unit tests must not depend on the developer's user-level config.
#[cfg(test)]
pub(crate) fn load_project_config(
    project_root: &std::path::Path,
    config_arguments: &shucked_config::ConfigArguments,
) -> anyhow::Result<shucked_config::ShuckConfig> {
    shucked_config::load_project_config_with_global(project_root, config_arguments, || Ok(None))
}
