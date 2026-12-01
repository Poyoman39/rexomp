use std::collections::HashMap;
use std::path::PathBuf;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::dashboard::Dashboard;
use crate::data::SourceData;
use crate::def::{DEFAULT, DefError, Definition, Definitions, LayerText};

pub struct PanelTemplate {
    pub name: &'static str,
    pub description: &'static str,
    pub toml: &'static str,
    pub panels: &'static [&'static str],
    pub since: &'static str,
    sample: &'static str,
}

pub const TEMPLATES: [PanelTemplate; 2] = [
    PanelTemplate {
        name: "issues",
        description: "Your Notion tickets (Stories, Feature feedback) and the GitHub PRs awaiting your review",
        toml: include_str!("templates/issues.toml"),
        panels: &["issues"],
        since: "1.0.0-rc.1",
        sample: include_str!("templates/issues.json"),
    },
    PanelTemplate {
        name: "worktrees",
        description: "Workers grouped by state: branch, current task, diffstat, tokens and cost, commits behind main",
        toml: include_str!("templates/worktrees.toml"),
        panels: &["worktrees"],
        since: "1.0.0-rc.1",
        sample: include_str!("templates/worktrees.json"),
    },
];

const PREVIEW_VIEW: &str = "preview";

pub fn get_template(name: &str) -> Option<&'static PanelTemplate> {
    TEMPLATES.iter().find(|template| template.name == name)
}

impl PanelTemplate {
    pub fn load(&self) -> Result<Definition, Vec<DefError>> {
        let preview = format!(
            "[views.{PREVIEW_VIEW}]\nframe = \"rounded\"\nheader = {{ left = \" template {name} · sample data\" }}\n\n[[views.{PREVIEW_VIEW}.layouts]]\nwhen = \"true\"\nroot = {{ col = [{panels}] }}\n",
            name = self.name,
            panels = self
                .panels
                .iter()
                .map(|id| format!("\"{id}\""))
                .collect::<Vec<_>>()
                .join(", "),
        );
        Definitions::load(&[
            LayerText {
                file: None,
                text: DEFAULT.to_owned(),
            },
            LayerText {
                file: Some(PathBuf::from(format!("templates/{}.toml", self.name))),
                text: self.toml.to_owned(),
            },
            LayerText {
                file: None,
                text: preview,
            },
        ])
    }

    fn get_samples(&self) -> HashMap<String, SourceData> {
        serde_json::from_str(self.sample).unwrap_or_default()
    }

    pub fn render_preview(
        &self,
        width: u16,
        height: u16,
        now: u64,
    ) -> Result<Buffer, Vec<DefError>> {
        let mut dash = Dashboard::new(self.load()?, PREVIEW_VIEW, "preview");
        let samples = self.get_samples();
        dash.sources(width, height).iter().for_each(|id| {
            dash.set_data(
                id,
                SourceData {
                    fetched_at: Some(now),
                    ..samples.get(id).cloned().unwrap_or_default()
                },
            )
        });
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        dash.render(area, &mut buf, now);
        dash.key("Tab");
        dash.render(area, &mut buf, now);
        let used = (0..height)
            .rev()
            .find(|y| (0..width).any(|x| buf.cell((x, *y)).is_some_and(|c| c.symbol() != " ")))
            .map_or(0, |y| y + 1);
        let cells = usize::from(width) * usize::from(used);
        Ok(Buffer {
            area: Rect::new(0, 0, width, used),
            content: buf.content[..cells].to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{TEMPLATES, get_template};
    use crate::text::{plain, width};

    const NOW: u64 = 1_764_590_400_000;

    #[test]
    fn every_template_validates_over_the_default() {
        TEMPLATES.iter().for_each(|template| {
            let def = template
                .load()
                .unwrap_or_else(|e| panic!("{}: {e:?}", template.name));
            assert!(
                template
                    .panels
                    .iter()
                    .all(|id| def.panels.contains_key(*id))
            );
        });
    }

    #[test]
    fn every_preview_fits_narrow_and_wide() {
        TEMPLATES.iter().for_each(|template| {
            [80u16, 130].into_iter().for_each(|columns| {
                let text = plain(&template.render_preview(columns, 60, NOW).unwrap());
                assert!(
                    text.lines().all(|line| width(line) <= usize::from(columns)),
                    "{}:\n{text}",
                    template.name
                );
                assert!(text.lines().count() > 4, "{}:\n{text}", template.name);
            })
        });
    }

    #[test]
    fn the_issues_preview_shows_every_section_and_a_review_row() {
        let text = plain(
            &get_template("issues")
                .unwrap()
                .render_preview(100, 60, NOW)
                .unwrap(),
        );
        ["Stories", "Feature feedback", "Review requests"]
            .iter()
            .for_each(|heading| assert!(text.contains(heading), "{text}"));
        assert!(
            text.contains("#20198 V2 framework · @camille-ingouf"),
            "{text}"
        );
    }

    #[test]
    fn the_worktrees_preview_groups_rows_and_shows_behind_only_when_set() {
        let text = plain(
            &get_template("worktrees")
                .unwrap()
                .render_preview(130, 60, NOW)
                .unwrap(),
        );
        ["Working", "Finished", "Open", "No tab"]
            .iter()
            .for_each(|group| assert!(text.contains(group), "{text}"));
        let row = |branch: &str| {
            text.lines()
                .find(|line| line.contains(branch))
                .unwrap_or_default()
                .to_owned()
        };
        assert!(
            row("fix/login-redirect").contains("· Run the e2e login tests"),
            "{text}"
        );
        assert!(
            row("fix/login-redirect").contains("4 files +120 -18"),
            "{text}"
        );
        assert!(
            row("fix/login-redirect").contains("22.8M tokens · $10.30"),
            "{text}"
        );
        assert!(row("fix/login-redirect").contains("↓25"), "{text}");
        assert!(!row("feat/csv-import").contains('↓'), "{text}");
    }
}
