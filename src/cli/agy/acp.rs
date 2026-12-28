//! agy cannot be told the id of a new session, so a short `agy acp` call creates it first.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use rexomp_domain::update::parse_version;
use rexomp_exec::{Cmd, Runner, System};
use serde_json::json;

use crate::cli::codex::rpc::{Names, Rpc};

const MINIMUM: (u64, u64, u64) = (1, 6, 4);
const VERSION: Duration = Duration::from_secs(10);
/// A first run unpacks agy's own files.
const REPLY: Duration = Duration::from_secs(30);
const NAMES: Names = Names {
    agent: "agy",
    program: "agy acp",
};

pub(super) fn check_version(agy: &Path) -> Result<(), String> {
    let output = System
        .run(&Cmd::new(agy, VERSION).arg("--version"))
        .map_err(|error| error.to_string())?;
    if !output.success() {
        return Err(format!("agy --version failed: {}", output.stderr.trim()));
    }
    supported(output.stdout.trim())
}

fn supported(version: &str) -> Result<(), String> {
    if parse_version(version).is_some_and(|v| (v.major, v.minor, v.patch) >= MINIMUM) {
        return Ok(());
    }
    let (major, minor, patch) = MINIMUM;
    Err(format!(
        "agy {version} is too old: rexomp needs {major}.{minor}.{patch} or later (update it with `agy update`)"
    ))
}

/// Creates a session in `cwd` and returns its id.
pub(super) fn create(agy: &Path, cwd: &Path) -> Result<String, String> {
    let mut command = Command::new(agy);
    command.arg("acp").current_dir(cwd);
    new_session(&mut Rpc::launch(&mut command, NAMES, REPLY)?, cwd)
}

fn new_session(rpc: &mut Rpc, cwd: &Path) -> Result<String, String> {
    rpc.call(
        "initialize",
        json!({"protocolVersion": 1, "clientCapabilities": {}}),
    )?;
    let created = rpc
        .call("session/new", json!({"cwd": cwd, "mcpServers": []}))
        .map_err(|error| {
            if error.contains("Authentication required") {
                "agy is not signed in: run `agy` once in a terminal and sign in, then try again"
                    .to_owned()
            } else {
                error
            }
        })?;
    created["sessionId"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "agy answered session/new without a session id".to_owned())
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::path::Path;
    use std::thread;
    use std::time::Duration;

    use serde_json::{Value, json};

    use super::{NAMES, Rpc, new_session, supported};

    fn answered(created: Value) -> Result<String, String> {
        let (ours, theirs) = UnixStream::pair().unwrap();
        thread::spawn(move || {
            let mut out = theirs.try_clone().unwrap();
            for line in BufReader::new(theirs).lines().map_while(Result::ok) {
                let request: Value = serde_json::from_str(&line).unwrap();
                let mut reply = match request["method"].as_str() {
                    Some("initialize") => json!({"result": {"protocolVersion": 1}}),
                    _ => created.clone(),
                };
                reply["id"] = request["id"].clone();
                writeln!(out, "{reply}").unwrap();
            }
        });
        let input = ours.try_clone().unwrap();
        let mut rpc = Rpc::over(ours, input, NAMES, Duration::from_secs(5));
        new_session(&mut rpc, Path::new("/w"))
    }

    #[test]
    fn a_new_session_gives_its_id_or_says_why_not() {
        assert_eq!(
            answered(json!({"result": {"sessionId": "u"}})),
            Ok("u".to_owned())
        );
        let refused = |message: &str| {
            answered(json!({"error": {"code": -32000, "message": message}})).unwrap_err()
        };
        assert!(refused("Authentication required").contains("not signed in"));
        assert_eq!(refused("full"), "agy refused session/new: full");
        assert!(answered(json!({"result": {}})).is_err());
    }

    #[test]
    fn an_agy_older_than_the_minimum_is_named_in_the_error() {
        assert_eq!(supported("1.6.4"), Ok(()));
        assert_eq!(supported("2.0.0"), Ok(()));
        let error = supported("1.6.3").unwrap_err();
        assert!(
            error.contains("1.6.3") && error.contains("1.6.4"),
            "{error}"
        );
        assert!(supported("").is_err());
    }
}
