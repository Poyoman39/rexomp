//! The program an agent pane runs: omp, or the test hook's command.

/// Test hook (E-T1): when set and non-empty, agent panes run `sh -c "$REXOMP_TEST_AGENT_CMD"`
/// instead of omp, so layouts, spawn, init and wrap run without a model. Not a user setting;
/// child panes inherit it with the other `REXOMP_*` variables.
pub const TEST_AGENT_CMD: &str = "REXOMP_TEST_AGENT_CMD";

pub struct AgentCommand;

impl AgentCommand {
    /// Argv of an agent pane, given the omp argv and the hook's value.
    pub fn argv(omp: Vec<String>, test_cmd: Option<&str>) -> Vec<String> {
        match test_cmd {
            Some(cmd) => vec!["sh".to_owned(), "-c".to_owned(), cmd.to_owned()],
            None => omp,
        }
    }

    /// [`Self::argv`] with the hook read from the environment.
    pub fn from_env(omp: Vec<String>) -> Vec<String> {
        Self::argv(omp, Self::test_command().as_deref())
    }

    /// The hook's command, when it is set.
    pub fn test_command() -> Option<String> {
        std::env::var(TEST_AGENT_CMD)
            .ok()
            .filter(|cmd| !cmd.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::AgentCommand;

    fn omp() -> Vec<String> {
        vec!["omp".to_owned(), "-e".to_owned(), "/pkg".to_owned()]
    }

    #[test]
    fn the_hook_replaces_omp() {
        assert_eq!(
            AgentCommand::argv(omp(), Some("bash --noprofile --norc")),
            ["sh", "-c", "bash --noprofile --norc"]
        );
    }

    #[test]
    fn no_hook_keeps_omp() {
        assert_eq!(AgentCommand::argv(omp(), None), omp());
    }
}
