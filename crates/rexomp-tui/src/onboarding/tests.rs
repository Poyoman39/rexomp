use std::sync::LazyLock;
use std::sync::mpsc::{self, Receiver};

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

use super::{
    Feature, OnboardingHost, OnboardingInput, Outcome, Setting, SettingChoice, Wizard,
    get_new_features,
};
use crate::button::{ButtonStyle, Look};
use crate::templates::{PanelTemplate, TEMPLATES};
use crate::text::plain;
use crate::theme::Theme;

const NOW: u64 = 1_764_590_400_000;

#[derive(Default)]
struct Recorder {
    calls: Vec<String>,
    refuse: bool,
}

impl OnboardingHost for Recorder {
    fn set(&mut self, path: &str, raw: &str) -> Result<String, String> {
        self.calls.push(format!("set {path}={raw}"));
        if self.refuse {
            Err(format!("{path}: refused"))
        } else {
            Ok(format!("{path} = {raw}"))
        }
    }

    fn apply_templates(&mut self, names: &[&str]) -> Receiver<Result<String, String>> {
        self.calls.push(format!("apply {}", names.join(",")));
        let (sender, receiver) = mpsc::channel();
        let _ = sender.send(if self.refuse {
            Err("apply refused".to_owned())
        } else {
            Ok("applied".to_owned())
        });
        receiver
    }

    fn open_config(&mut self) -> Result<String, String> {
        self.calls.push("open config".to_owned());
        Ok("opened config".to_owned())
    }

    fn open_defaults(&mut self) -> Result<String, String> {
        self.calls.push("open defaults".to_owned());
        Ok("opened defaults".to_owned())
    }

    fn open_setup(&mut self) -> Result<String, String> {
        self.calls.push("open setup".to_owned());
        Ok("opened setup".to_owned())
    }

    fn mark_done(&mut self, step: &str) {
        self.calls.push(format!("done {step}"));
    }

    fn finish(&mut self) {
        self.calls.push("finish".to_owned());
    }
}

fn build_setting(
    path: &str,
    choice: SettingChoice,
    current: Option<&str>,
    detected: Option<&str>,
) -> Setting {
    Setting {
        path: path.to_owned(),
        since: "1.0.0-rc.1".to_owned(),
        simple: true,
        choice,
        current: current.map(str::to_owned),
        detected: detected.map(str::to_owned),
        description: format!("About {path}."),
        warning: None,
    }
}

fn build_settings(buttons_since: &str) -> Vec<Setting> {
    vec![
        build_setting("ui.icons", SettingChoice::Bool, Some("true"), None),
        Setting {
            since: buttons_since.to_owned(),
            ..build_setting(
                "ui.buttons",
                SettingChoice::Enum(vec![
                    "flat".to_owned(),
                    "boxed".to_owned(),
                    "none".to_owned(),
                ]),
                Some("boxed"),
                None,
            )
        },
        build_setting("worktree.editor", SettingChoice::Text, None, Some("zed")),
    ]
}

fn build_wizard(done: &[&str]) -> Wizard {
    Wizard::new(OnboardingInput {
        settings: build_settings("1.0.0-rc.1"),
        templates: TEMPLATES.iter().collect(),
        done: done.iter().map(|step| (*step).to_owned()).collect(),
        installed: vec!["issues".to_owned()],
        seen: None,
        look: Look::default(),
        step: None,
        current: "1.0.0-rc.1".to_owned(),
    })
}

fn build_theme_wizard(done: &[&str], color_theme: Option<&str>) -> Wizard {
    let theme_settings = [
        build_setting("ui.color_theme", SettingChoice::Text, color_theme, None),
        build_setting("ui.button_style", SettingChoice::Text, None, None),
        build_setting("ui.button_images", SettingChoice::Bool, None, None),
    ];
    Wizard::new(OnboardingInput {
        settings: build_settings("1.0.0-rc.1")
            .into_iter()
            .chain(theme_settings)
            .collect(),
        templates: TEMPLATES.iter().collect(),
        done: done.iter().map(|step| (*step).to_owned()).collect(),
        installed: vec!["issues".to_owned()],
        seen: None,
        look: Look::default(),
        step: None,
        current: "1.0.0-rc.1".to_owned(),
    })
}

static UPGRADE_TEMPLATES: LazyLock<[PanelTemplate; 2]> = LazyLock::new(|| {
    let [mut issues, mut worktrees, ..] = TEMPLATES;
    issues.since = "1.0.0-rc.1";
    worktrees.since = "1.1.0";
    [issues, worktrees]
});

fn build_upgrade_wizard(done: &[&str]) -> Wizard {
    Wizard::new(OnboardingInput {
        settings: build_settings("1.1.0"),
        templates: UPGRADE_TEMPLATES.iter().collect(),
        done: done.iter().map(|step| (*step).to_owned()).collect(),
        look: Look::default(),
        step: None,
        installed: vec!["issues".to_owned()],
        seen: Some("1.0.0-rc.1".to_owned()),
        current: "1.1.0".to_owned(),
    })
}

fn press_all(wizard: &mut Wizard, host: &mut Recorder, keys: &[KeyCode]) -> Option<Outcome> {
    keys.iter().fold(None, |outcome, key| {
        outcome.or_else(|| wizard.press(*key, host))
    })
}

fn render_buffer(wizard: &mut Wizard, columns: u16) -> Buffer {
    let area = Rect::new(0, 0, columns, 40);
    let mut buf = Buffer::empty(area);
    wizard.render(area, &mut buf, NOW);
    buf
}

fn render(wizard: &mut Wizard, columns: u16) -> String {
    plain(&render_buffer(wizard, columns))
}

fn find_text(buf: &Buffer, text: &str) -> (u16, u16) {
    let symbols: Vec<String> = text.chars().map(String::from).collect();
    (0..buf.content.len())
        .map(|index| buf.pos_of(index))
        .find(|&(x, y)| {
            symbols.iter().zip(x..).all(|(symbol, column)| {
                buf.cell((column, y))
                    .is_some_and(|cell| cell.symbol() == symbol)
            })
        })
        .unwrap_or_else(|| panic!("{text:?} not in\n{}", plain(buf)))
}

fn click_text(wizard: &mut Wizard, host: &mut Recorder, text: &str) -> Option<Outcome> {
    let (x, y) = find_text(&render_buffer(wizard, 120), text);
    wizard.click(x, y, host)
}

fn build_worktrees_preview() -> Wizard {
    let mut wizard = build_wizard(&["settings"]);
    wizard.press(KeyCode::Down, &mut Recorder::default());
    wizard
}

#[test]
fn settings_toggle_cycle_and_type_through_the_host() {
    let mut wizard = build_wizard(&[]);
    let mut host = Recorder::default();
    let keys = [
        KeyCode::Enter,
        KeyCode::Down,
        KeyCode::Char(' '),
        KeyCode::Enter,
        KeyCode::Down,
        KeyCode::Enter,
        KeyCode::Backspace,
        KeyCode::Char('s'),
        KeyCode::Char('q'),
        KeyCode::Enter,
    ];
    assert_eq!(press_all(&mut wizard, &mut host, &keys), None);
    assert_eq!(
        host.calls,
        [
            "set ui.icons=false",
            "set ui.buttons=none",
            "set ui.buttons=flat",
            "set worktree.editor=zesq"
        ]
    );
    assert_eq!(wizard.settings[2].current.as_deref(), Some("zesq"));
    assert_eq!(wizard.status, Some(Ok("worktree.editor = zesq".to_owned())));
}

#[test]
fn escape_cancels_a_text_input_without_leaving() {
    let mut wizard = build_wizard(&[]);
    let mut host = Recorder::default();
    let keys = [
        KeyCode::Down,
        KeyCode::Down,
        KeyCode::Enter,
        KeyCode::Char('x'),
        KeyCode::Esc,
    ];
    assert_eq!(press_all(&mut wizard, &mut host, &keys), None);
    assert!(host.calls.is_empty());
    assert_eq!(wizard.input, None);
    assert_eq!(wizard.settings[2].current, None);
}

#[test]
fn a_refused_setting_keeps_its_value_and_shows_the_error() {
    let mut wizard = build_wizard(&[]);
    let mut host = Recorder {
        refuse: true,
        ..Recorder::default()
    };
    assert_eq!(wizard.press(KeyCode::Enter, &mut host), None);
    assert_eq!(wizard.settings[0].current.as_deref(), Some("true"));
    assert_eq!(wizard.status, Some(Err("ui.icons: refused".to_owned())));
    assert!(render(&mut wizard, 100).contains("ui.icons: refused"));
}

#[test]
fn going_through_every_step_applies_the_picked_templates_and_finishes() {
    let mut wizard = build_wizard(&[]);
    let mut host = Recorder::default();
    let keys = [
        KeyCode::Down,
        KeyCode::Down,
        KeyCode::Down,
        KeyCode::Down,
        KeyCode::Enter,
        KeyCode::Down,
        KeyCode::Char(' '),
        KeyCode::Enter,
    ];
    assert_eq!(
        press_all(&mut wizard, &mut host, &keys),
        Some(Outcome::Finished)
    );
    assert_eq!(
        host.calls,
        ["done settings", "apply issues,worktrees", "finish"]
    );
}

#[test]
fn no_picked_template_moves_on_without_applying() {
    let mut wizard = build_wizard(&["settings"]);
    let mut host = Recorder::default();
    assert_eq!(
        press_all(
            &mut wizard,
            &mut host,
            &[KeyCode::Char(' '), KeyCode::Enter]
        ),
        Some(Outcome::Finished)
    );
    assert_eq!(host.calls, ["done templates", "finish"]);
}

#[test]
fn an_apply_runs_while_the_next_step_shows_and_only_a_success_marks_templates_done() {
    [
        (false, vec!["settings", "templates"]),
        (true, vec!["settings"]),
    ]
    .into_iter()
    .for_each(|(refuse, done)| {
        let mut wizard = build_theme_wizard(&["settings"], None);
        let mut host = Recorder {
            refuse,
            ..Recorder::default()
        };
        assert_eq!(wizard.press(KeyCode::Enter, &mut host), None);
        assert_eq!(super::STEPS[wizard.step].name, "theme");
        assert!(render(&mut wizard, 120).contains("Pistache is applying templates"));
        wizard.receive_apply(&mut host, None);
        assert_eq!(wizard.done, done);
        assert_eq!(wizard.status.as_ref().map(Result::is_ok), Some(!refuse));
        assert!(!render(&mut wizard, 120).contains("Pistache is applying templates"));
    });
}

#[test]
fn right_and_tab_on_the_last_step_do_nothing_and_save_and_finish_finishes() {
    let mut wizard = build_theme_wizard(&["settings", "templates"], None);
    let mut host = Recorder::default();
    assert_eq!(super::STEPS[wizard.step].name, "theme");
    assert_eq!(
        press_all(
            &mut wizard,
            &mut host,
            &[KeyCode::Right, KeyCode::Tab, KeyCode::Enter]
        ),
        None
    );
    assert_eq!(super::STEPS[wizard.step].name, "theme");
    assert!(host.calls.is_empty(), "{:?}", host.calls);
    assert!(!render(&mut wizard, 120).contains("Continue"));
    assert_eq!(
        click_text(&mut wizard, &mut host, "Save and finish"),
        Some(Outcome::Finished)
    );
    assert_eq!(
        host.calls,
        [
            "set ui.color_theme=btop",
            "set ui.button_style=two-tone",
            "set ui.button_images=false",
            "done theme",
            "finish"
        ]
    );
}

#[test]
fn hover_and_arrows_move_only_the_marker_and_a_click_selects_a_theme_or_a_style() {
    let mut wizard = build_theme_wizard(&["settings", "templates"], Some("classic"));
    let mut host = Recorder::default();
    let (x, y) = find_text(&render_buffer(&mut wizard, 120), "○ btop");
    wizard.move_pointer(x, y);
    assert_eq!(wizard.press(KeyCode::Up, &mut host), None);
    let text = render(&mut wizard, 120);
    assert!(
        text.contains("› ○ btop") && text.contains("● classic"),
        "{text}"
    );
    assert_eq!(wizard.click(x, y, &mut host), None);
    assert!(render(&mut wizard, 120).contains("› ● btop"));
    assert_eq!(click_text(&mut wizard, &mut host, "○ left-bar"), None);
    assert_eq!(wizard.look.style, ButtonStyle::LeftBar);
    assert!(render(&mut wizard, 120).contains("› ● left-bar"));
    assert_eq!(click_text(&mut wizard, &mut host, "○ image"), None);
    assert!(wizard.look.images);
    assert!(host.calls.is_empty(), "{:?}", host.calls);
}

#[test]
fn the_cursor_previews_the_option_under_it_and_only_select_and_save_check_and_write_it() {
    let mut wizard = build_theme_wizard(&["settings", "templates"], Some("classic"));
    let mut host = Recorder::default();
    let checked = (wizard.preset, wizard.look);
    wizard.press(KeyCode::Up, &mut host);
    assert_eq!(wizard.get_previewed_theme(), (0, checked.1));
    (wizard.cursor..super::STYLE_ROW + 1).for_each(|_| {
        wizard.press(KeyCode::Down, &mut host);
    });
    let left_bar = Look {
        style: ButtonStyle::LeftBar,
        ..checked.1
    };
    assert_eq!(wizard.get_previewed_theme(), (checked.0, left_bar));
    (wizard.cursor..super::IMAGES_ROW).for_each(|_| {
        wizard.press(KeyCode::Down, &mut host);
    });
    let image = Look {
        images: true,
        ..checked.1
    };
    assert_eq!(wizard.get_previewed_theme(), (checked.0, image));
    let text = render(&mut wizard, 120);
    assert!(
        text.contains("› ○ image") && text.contains("● text") && text.contains("● two-tone"),
        "{text}"
    );
    assert_eq!(wizard.previewed, (checked.0, image));
    assert_eq!((wizard.preset, wizard.look), checked);
    wizard.press(KeyCode::Char(' '), &mut host);
    assert_eq!((wizard.preset, wizard.look), (checked.0, image));
    assert!(host.calls.is_empty(), "{:?}", host.calls);
    press_all(&mut wizard, &mut host, &[KeyCode::Down, KeyCode::Down]);
    assert_eq!(wizard.cursor, super::CONTINUE_ROW);
    assert_eq!(wizard.get_previewed_theme(), (checked.0, image));
    assert_eq!(
        wizard.press(KeyCode::Enter, &mut host),
        Some(Outcome::Finished)
    );
    assert_eq!(
        host.calls,
        [
            "set ui.color_theme=classic",
            "set ui.button_style=two-tone",
            "set ui.button_images=true",
            "done theme",
            "finish"
        ]
    );
}

#[test]
fn clicking_a_template_row_toggles_it() {
    let mut wizard = build_wizard(&["settings"]);
    let mut host = Recorder::default();
    assert_eq!(click_text(&mut wizard, &mut host, "[ ] worktrees"), None);
    assert_eq!(wizard.picked[..2], [true, true]);
    assert_eq!(wizard.cursor, 1);
    assert_eq!(click_text(&mut wizard, &mut host, "[x] worktrees"), None);
    assert_eq!(wizard.picked[..2], [true, false]);
    assert!(host.calls.is_empty(), "{:?}", host.calls);
}

#[test]
fn finishing_while_an_apply_runs_keeps_the_spinner_on_screen_and_does_not_mark_templates() {
    let mut wizard = build_theme_wizard(&["settings"], None);
    let mut host = Recorder::default();
    assert_eq!(wizard.press(KeyCode::Enter, &mut host), None);
    assert_eq!(
        click_text(&mut wizard, &mut host, "Save and finish"),
        Some(Outcome::Finished)
    );
    let text = render(&mut wizard, 120);
    assert!(text.contains("Color theme"), "{text}");
    assert!(text.contains("Pistache is applying templates"), "{text}");
    wizard.receive_apply(&mut host, Some(Outcome::Finished));
    assert!(wizard.applying.is_none());
    assert!(
        !host.calls.iter().any(|call| call == "done templates"),
        "{:?}",
        host.calls
    );
}

#[test]
fn finished_and_empty_steps_are_skipped_and_theme_is_never_reached() {
    let wizard = build_wizard(&["settings"]);
    assert_eq!(super::STEPS[wizard.step].name, "templates");
    assert!(build_wizard(&["settings", "templates"]).is_over());
    let empty = Wizard::new(OnboardingInput {
        settings: Vec::new(),
        templates: TEMPLATES.iter().collect(),
        done: Vec::new(),
        installed: Vec::new(),
        seen: None,
        current: "1.0.0-rc.1".to_owned(),
        look: Look::default(),
        step: None,
    });
    assert_eq!(super::STEPS[empty.step].name, "templates");
}

#[test]
fn a_forced_step_opens_even_when_every_step_is_done_and_i_opens_the_setup_agent() {
    let mut wizard = Wizard::new(OnboardingInput {
        settings: build_settings("1.0.0-rc.1"),
        templates: TEMPLATES.iter().collect(),
        done: ["settings", "templates", "theme"]
            .map(str::to_owned)
            .to_vec(),
        installed: Vec::new(),
        seen: None,
        current: "1.0.0-rc.1".to_owned(),
        look: Look::default(),
        step: Some("settings".to_owned()),
    });
    assert_eq!(super::STEPS[wizard.step].name, "settings");
    let mut host = Recorder::default();
    assert_eq!(wizard.press(KeyCode::Char('i'), &mut host), None);
    assert_eq!(host.calls, ["open setup"]);
}

#[test]
fn skip_finishes_and_later_leaves_without_a_call() {
    let mut host = Recorder::default();
    assert_eq!(
        build_wizard(&[]).press(KeyCode::Char('s'), &mut host),
        Some(Outcome::Skipped)
    );
    assert_eq!(host.calls, ["finish"]);
    [KeyCode::Char('q'), KeyCode::Esc]
        .into_iter()
        .for_each(|key| {
            let mut host = Recorder::default();
            assert_eq!(
                build_wizard(&[]).press(key, &mut host),
                Some(Outcome::Later)
            );
            assert!(host.calls.is_empty());
        });
}

#[test]
fn the_templates_step_previews_the_highlighted_template() {
    let mut wizard = build_wizard(&["settings"]);
    let mut host = Recorder::default();
    let first = render(&mut wizard, 140);
    assert!(first.contains("[x] issues  installed"), "{first}");
    assert!(first.contains("template issues · sample data"), "{first}");
    assert!(first.contains("↑↓ move · ␣ pick"), "{first}");
    wizard.press(KeyCode::Down, &mut host);
    let second = render(&mut wizard, 140);
    assert!(
        second.contains("template worktrees · sample data"),
        "{second}"
    );
}

#[test]
fn the_worktrees_preview_in_a_split_pane_shows_indented_rows_with_diffstat() {
    let mut wizard = build_worktrees_preview();
    let buf = render_buffer(&mut wizard, 120);
    let (_, y) = find_text(&buf, "│  fix/login-redirect  \u{f408} #12 · Run");
    [
        ("fix/login-redirect", "light-green"),
        ("4 files", "dark-gray"),
        ("+120", "green dim"),
        ("-18", "red dim"),
    ]
    .iter()
    .for_each(|(text, spec)| {
        let (x, row) = find_text(&buf, text);
        let expected = Theme::get(spec);
        assert_eq!(
            (
                row,
                buf[(x, row)].fg,
                buf[(x, row)].modifier.contains(Modifier::DIM)
            ),
            (
                y,
                expected.fg.unwrap_or_default(),
                expected.add_modifier.contains(Modifier::DIM)
            ),
            "{text}:\n{}",
            plain(&buf)
        );
    });
}

#[test]
fn a_mouse_move_over_a_preview_row_hovers_it_and_the_keyboard_row_keeps_its_tint() {
    let mut wizard = build_worktrees_preview();
    let before = render_buffer(&mut wizard, 120);
    let (x, y) = find_text(&before, "feat/csv-import");
    assert_eq!(before[(x, y)].bg, Color::Reset);
    wizard.move_pointer(x, y);
    let after = render_buffer(&mut wizard, 120);
    let (selected_x, selected_y) = find_text(&after, "fix/login-redirect");
    assert_eq!(
        (after[(x, y)].bg, after[(selected_x, selected_y)].bg),
        (Color::Rgb(0x22, 0x25, 0x2e), Color::Rgb(0x28, 0x2c, 0x38))
    );
    assert_eq!(wizard.track_pointer(), Some(true));
}

#[test]
fn a_setting_warning_is_drawn_at_the_end_of_its_line() {
    let mut wizard = Wizard::new(OnboardingInput {
        settings: vec![
            Setting {
                warning: Some("Rex autobalance is on".to_owned()),
                ..build_setting(
                    "ui.subagent_layout",
                    SettingChoice::Text,
                    Some("auto"),
                    None,
                )
            },
            build_setting("ui.icons", SettingChoice::Bool, Some("true"), None),
        ],
        templates: Vec::new(),
        done: Vec::new(),
        installed: Vec::new(),
        seen: None,
        look: Look::default(),
        step: None,
        current: "1.0.0-rc.1".to_owned(),
    });
    let text = render(&mut wizard, 100);
    let line = text
        .lines()
        .find(|line| line.contains("ui.subagent_layout"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(line.contains("auto  Rex autobalance is on"), "{text}");
    assert_eq!(text.matches("Rex autobalance is on").count(), 1, "{text}");
}

#[test]
fn the_settings_step_shows_current_values_and_detected_suggestions() {
    let text = render(&mut build_wizard(&[]), 100);
    assert!(text.contains("ui.icons         true"), "{text}");
    assert!(text.contains("zed (detected)"), "{text}");
    assert!(
        text.contains(
            "↑↓ move · ⏎ change · a advanced · c config · d defaults · i agent · ←→ step"
        ),
        "{text}"
    );
    assert!(text.contains("theme"), "{text}");
    assert!(!text.contains("new "), "{text}");
}

#[test]
fn the_settings_step_describes_the_selected_key_and_lists_enum_values() {
    let mut wizard = build_wizard(&[]);
    let mut host = Recorder::default();
    let first = render(&mut wizard, 100);
    assert!(first.contains("About ui.icons."), "{first}");
    assert!(!first.contains("values:"), "{first}");
    wizard.press(KeyCode::Down, &mut host);
    let second = render(&mut wizard, 100);
    assert!(second.contains("About ui.buttons."), "{second}");
    assert!(second.contains("values: flat · boxed · none"), "{second}");
    assert!(!second.contains("About ui.icons."), "{second}");
    press_all(&mut wizard, &mut host, &[KeyCode::Down, KeyCode::Down]);
    let last = render(&mut wizard, 100);
    assert!(!last.contains("About "), "{last}");
}

#[test]
fn an_upgrade_lists_new_settings_first_with_a_tag() {
    let mut wizard = build_upgrade_wizard(&[]);
    let paths: Vec<&str> = wizard
        .settings
        .iter()
        .map(|setting| setting.path.as_str())
        .collect();
    assert_eq!(paths, ["ui.buttons", "ui.icons", "worktree.editor"]);
    let text = render(&mut wizard, 100);
    assert!(text.contains(" › new ui.buttons "), "{text}");
    assert!(text.contains("       ui.icons "), "{text}");
    assert!(text.contains("About ui.buttons."), "{text}");
}

#[test]
fn an_upgrade_lists_new_templates_first_with_a_tag() {
    let mut wizard = build_upgrade_wizard(&["settings"]);
    let mut host = Recorder::default();
    let text = render(&mut wizard, 140);
    assert!(text.contains(" › new [ ] worktrees"), "{text}");
    assert!(text.contains("       [x] issues  installed"), "{text}");
    press_all(
        &mut wizard,
        &mut host,
        &[KeyCode::Char(' '), KeyCode::Enter],
    );
    assert_eq!(host.calls, ["apply worktrees,issues", "finish"]);
}

#[test]
fn right_and_tab_continue_from_settings() {
    [KeyCode::Right, KeyCode::Tab].into_iter().for_each(|key| {
        let mut wizard = build_wizard(&[]);
        let mut host = Recorder::default();
        assert_eq!(wizard.press(key, &mut host), None);
        assert_eq!(host.calls, ["done settings"]);
        assert_eq!(super::STEPS[wizard.step].name, "templates");
    });
}

#[test]
fn left_and_back_tab_show_settings_again_without_duplicating_done() {
    [KeyCode::Left, KeyCode::BackTab]
        .into_iter()
        .for_each(|key| {
            let mut wizard = build_wizard(&["settings"]);
            let mut host = Recorder::default();
            assert_eq!(wizard.press(key, &mut host), None);
            assert_eq!(super::STEPS[wizard.step].name, "settings");
            assert_eq!(wizard.press(KeyCode::Right, &mut host), None);
            assert_eq!(super::STEPS[wizard.step].name, "templates");
            assert_eq!(wizard.done, ["settings"]);
            assert_eq!(host.calls, ["done settings"]);
        });
}

#[test]
fn clicking_the_continue_button_continues() {
    let mut wizard = build_wizard(&[]);
    let mut host = Recorder::default();
    let buf = render_buffer(&mut wizard, 100);
    let (x, y) = find_text(&buf, "Continue");
    assert_eq!(wizard.click(x, y, &mut host), None);
    assert_eq!(host.calls, ["done settings"]);
    assert_eq!(super::STEPS[wizard.step].name, "templates");
}

#[test]
fn clicking_a_breadcrumb_step_shows_it_without_saving_and_skips_hidden_steps() {
    let mut wizard = build_wizard(&[]);
    let mut host = Recorder::default();
    let (x, y) = find_text(&render_buffer(&mut wizard, 100), "templates");
    assert_eq!(wizard.click(x + 8, y, &mut host), None);
    assert_eq!(super::STEPS[wizard.step].name, "templates");
    let (x, y) = find_text(&render_buffer(&mut wizard, 100), "theme");
    assert_eq!(wizard.click(x, y, &mut host), None);
    assert_eq!(super::STEPS[wizard.step].name, "templates");
    let (x, y) = find_text(&render_buffer(&mut wizard, 100), "settings");
    assert_eq!(wizard.click(x, y, &mut host), None);
    assert_eq!(super::STEPS[wizard.step].name, "settings");
    assert!(host.calls.is_empty(), "{:?}", host.calls);
}

#[test]
fn simple_mode_hides_advanced_settings_until_a_toggles_them() {
    let mut wizard = Wizard::new(OnboardingInput {
        settings: vec![
            Setting {
                simple: false,
                ..build_setting("models.master", SettingChoice::Text, None, None)
            },
            build_setting("ui.icons", SettingChoice::Bool, Some("true"), None),
        ],
        templates: Vec::new(),
        done: Vec::new(),
        installed: Vec::new(),
        seen: None,
        look: Look::default(),
        step: None,
        current: "1.0.0-rc.1".to_owned(),
    });
    let mut host = Recorder::default();
    let simple = render(&mut wizard, 100);
    assert!(!simple.contains("models.master"), "{simple}");
    assert_eq!(wizard.press(KeyCode::Enter, &mut host), None);
    assert_eq!(host.calls, ["set ui.icons=false"]);
    press_all(&mut wizard, &mut host, &[KeyCode::Down, KeyCode::Char('a')]);
    let advanced = render(&mut wizard, 100);
    assert!(advanced.contains("models.master"), "{advanced}");
    assert!(advanced.contains("a simple"), "{advanced}");
    press_all(&mut wizard, &mut host, &[KeyCode::Down, KeyCode::Enter]);
    assert_eq!(host.calls, ["set ui.icons=false", "set ui.icons=true"]);
}

#[test]
fn open_config_and_defaults_report_through_the_status_line() {
    let mut wizard = build_wizard(&[]);
    let mut host = Recorder::default();
    assert_eq!(wizard.press(KeyCode::Char('c'), &mut host), None);
    assert_eq!(wizard.status, Some(Ok("opened config".to_owned())));
    let buf = render_buffer(&mut wizard, 100);
    let (x, y) = find_text(&buf, "Open defaults");
    assert_eq!(wizard.click(x, y, &mut host), None);
    assert_eq!(host.calls, ["open config", "open defaults"]);
    assert_eq!(super::STEPS[wizard.step].name, "settings");
}

fn to_keys(pairs: &[(&str, &str)]) -> Vec<(String, String, String)> {
    pairs
        .iter()
        .map(|(path, since)| {
            (
                (*path).to_owned(),
                (*since).to_owned(),
                format!("About {path}."),
            )
        })
        .collect()
}

fn to_names(features: &[Feature]) -> Vec<String> {
    features
        .iter()
        .map(|feature| format!("{} {} {}", feature.kind, feature.name, feature.description))
        .collect()
}

#[test]
fn new_features_are_those_after_seen_up_to_current() {
    let keys = to_keys(&[
        ("ui.icons", "1.0.0-rc.1"),
        ("worktree.editor", "1.0.0-rc.1"),
    ]);
    assert_eq!(
        to_names(&get_new_features("0.16.0", "1.0.0-rc.1", &keys)),
        [
            "setting ui.icons About ui.icons.",
            "setting worktree.editor About worktree.editor.",
            "template worktrees RexompTabs grouped by state: branch, current task, diffstat, tokens and cost, commits behind main",
        ]
    );
    assert!(get_new_features("1.0.0-rc.1", "1.0.0-rc.1", &keys).is_empty());
    assert!(get_new_features("1.1.0", "1.0.0-rc.1", &keys).is_empty());
}

#[test]
fn skipping_versions_shows_every_one_in_between_and_ignores_bad_versions() {
    let keys = to_keys(&[
        ("ui.icons", "1.0.0-rc.1"),
        ("ui.theme", "1.1.0"),
        ("inbox.on_open", "1.2.0"),
        ("ui.later", "1.3.0"),
        ("ui.broken", "soon"),
    ]);
    assert_eq!(
        to_names(&get_new_features("1.0.0", "1.2.0", &keys)),
        [
            "setting ui.theme About ui.theme.",
            "setting inbox.on_open About inbox.on_open."
        ]
    );
    assert!(get_new_features("unknown", "1.2.0", &keys).is_empty());
}
