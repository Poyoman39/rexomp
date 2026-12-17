use std::path::Path;
use std::time::Duration;

use rexomp_client::lifecycle::message::MessageCommand;
use rexomp_domain::inbox::MessageKind;
use rexomp_domain::ports::Rex;
use rexomp_exec::{Cmd, Runner, System};
use rexomp_plugin::api::Consent;
use rexomp_store::clock::{Millis, SystemClock};
use rexomp_store::inbox::InboxTarget;
use rexomp_tui::data::Record;
use serde_json::{Value, json};

use super::host::DashHost;
use crate::cli::shared::Shared;

impl DashHost {
    pub(super) fn jump(&self, target: &str) -> Result<Option<String>, String> {
        let (session, window) = target.split_once('|').ok_or("this row has no tab")?;
        if window.is_empty() {
            return Err("this rexompTab has no tab: /rx-respawn it".to_owned());
        }
        let apps = self.rex.apps().map_err(|e| e.to_string())?;
        let app = apps.first().ok_or("no Rex app is connected")?;
        self.rex
            .select(&app.client_id, session, window)
            .map_err(|e| e.to_string())?;
        Ok(None)
    }

    pub(super) fn open_url(&self, url: &str) -> Result<Option<String>, String> {
        if url.is_empty() {
            return Err("no URL".to_owned());
        }
        Shared::open_url(url)?;
        Ok(None)
    }

    pub(super) fn run_argv(
        &self,
        argv: &[String],
        pane: &bool,
        zoom: &bool,
        label: &Option<String>,
    ) -> Result<Option<String>, String> {
        let (program, args) = argv.split_first().ok_or("empty command")?;
        let program = if program == "rexomp" {
            self.bin.display().to_string()
        } else {
            program.clone()
        };
        if *pane {
            let mut pane_args = vec![
                "pane".to_owned(),
                "open".to_owned(),
                "--kind".to_owned(),
                "service".to_owned(),
                "--label".to_owned(),
                label
                    .clone()
                    .filter(|l| !l.is_empty())
                    .unwrap_or_else(|| argv.join(" ")),
                "--".to_owned(),
                program,
            ];
            pane_args.extend(args.iter().cloned());
            let mut cmd = Cmd::new(&self.bin, Duration::from_secs(10))
                .args(pane_args)
                .cwd(self.run_cwd());
            if let Some(anchor) = &self.anchor {
                cmd = cmd.env("REXOMP_ANCHOR_BLOCK", anchor);
            }
            if let Some(slug) = &self.slug {
                cmd = cmd.env("REXOMP_SLUG", slug);
            }
            let out = System.run(&cmd).map_err(|e| e.to_string())?;
            return if out.success() {
                if *zoom {
                    self.rex
                        .block_zoom(out.stdout.trim())
                        .map_err(|e| e.to_string())?;
                }
                Ok(None)
            } else {
                Err(out.stderr.trim().to_owned())
            };
        }
        let cmd = self.anchor.iter().fold(
            Cmd::new(&program, Duration::from_secs(30))
                .args(args)
                .cwd(self.run_cwd()),
            |cmd, anchor| cmd.env("REXOMP_ANCHOR_BLOCK", anchor),
        );
        let out = System.run(&cmd).map_err(|e| e.to_string())?;
        let first = |text: &str| text.lines().next().unwrap_or_default().to_owned();
        if out.success() {
            Ok(Some(first(&out.stdout)).filter(|t| !t.is_empty()))
        } else {
            Err(first(&out.stderr))
        }
    }

    pub(super) fn send_to_master(&self, text: &str) -> Result<Option<String>, String> {
        MessageCommand::post(
            &self.dir,
            SystemClock.millis(),
            &InboxTarget::Masters,
            MessageKind::Plugin,
            format!("dashboard:{}", self.view),
            text,
        )
        .map_err(|e| e.message)?;
        Ok(Some("sent to the master".to_owned()))
    }

    pub(super) fn edit_dashboard(&self) -> Result<Option<String>, String> {
        let mut cmd = Cmd::new(&self.bin, Duration::from_secs(10)).args(["dashboard", "edit"]);
        if let Some(anchor) = &self.anchor {
            cmd = cmd.env("REX_BLOCK", anchor).env("REXOMP_ROLE", "master");
        }
        let out = System.run(&cmd).map_err(|e| e.to_string())?;
        if out.success() {
            Ok(Some("the dashboard agent opened in a new tab".to_owned()))
        } else {
            Err(out.stderr.trim().to_owned())
        }
    }

    pub(super) fn open_editor(&self, path: &str) -> Result<Option<String>, String> {
        self.editor
            .as_ref()
            .map_err(Clone::clone)?
            .open(
                Path::new(path),
                &self.run_cwd(),
                &self.dir.logs().join("editor.log"),
            )
            .map(Some)
    }

    pub(super) fn plugin_action(
        &self,
        action: &str,
        item: &Option<Record>,
        confirmed: &bool,
    ) -> Result<Option<String>, String> {
        let (plugin, id) = action
            .strip_prefix("plugin:")
            .and_then(|rest| rest.split_once('/'))
            .ok_or_else(|| format!("bad action {action}: plugin:<plugin>/<action>"))?;
        let consent = if *confirmed {
            Consent::Yes
        } else {
            Consent::Tty
        };
        let target = json!({ "item": item, "view": self.view, "slug": self.slug });
        let answer = self
            .plugins_now()
            .invoke(plugin, id, target, consent)
            .map_err(|e| e.to_string())?;
        Ok(answer
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_owned))
    }
}
