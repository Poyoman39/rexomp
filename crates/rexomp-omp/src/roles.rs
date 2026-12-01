//! Model roles (§7.6, E-W10): `@role` is passed to omp only when omp knows that role.

use std::time::Duration;

use rexomp_exec::{Cmd, Runner};
use serde_json::Value;

pub struct ModelRoles;

impl ModelRoles {
    /// The `--model` value for `configured`: an explicit model as is, a `@role` only if
    /// `omp config get modelRoles` lists it, else none (omp's default).
    pub fn model(runner: &dyn Runner, deadline: Duration, configured: &str) -> Option<String> {
        let configured = configured.trim();
        let Some(role) = configured.strip_prefix('@') else {
            return (!configured.is_empty()).then(|| configured.to_owned());
        };
        let cmd = Cmd::new("omp", deadline).args(["config", "get", "modelRoles", "--json"]);
        let output = runner.run(&cmd).ok().filter(|output| output.success())?;
        Self::known(&output.stdout, role).then(|| configured.to_owned())
    }

    fn known(json: &str, role: &str) -> bool {
        serde_json::from_str::<Value>(json)
            .ok()
            .and_then(|value| value.get("value").cloned())
            .is_some_and(|roles| roles.get(role).is_some_and(|model| !model.is_null()))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rexomp_exec::{Cmd, ExecError, Output, Runner};

    use super::ModelRoles;

    struct Omp(&'static str);

    impl Runner for Omp {
        fn run(&self, _: &Cmd) -> Result<Output, ExecError> {
            Ok(Output {
                code: 0,
                stdout: self.0.to_owned(),
                stderr: String::new(),
            })
        }
    }

    const ROLES: &str =
        r#"{"key": "modelRoles", "value": {"default": "a/b", "rexomp-worker": "a/c"}}"#;

    #[test]
    fn a_role_is_used_only_when_omp_knows_it() {
        let d = Duration::from_secs(5);
        assert_eq!(
            ModelRoles::model(&Omp(ROLES), d, "@rexomp-worker").as_deref(),
            Some("@rexomp-worker")
        );
        assert_eq!(ModelRoles::model(&Omp(ROLES), d, "@eclips-worker"), None);
        assert_eq!(
            ModelRoles::model(&Omp("not json"), d, "@rexomp-worker"),
            None
        );
        assert_eq!(
            ModelRoles::model(&Omp(ROLES), d, "opus").as_deref(),
            Some("opus")
        );
        assert_eq!(ModelRoles::model(&Omp(ROLES), d, ""), None);
    }
}
