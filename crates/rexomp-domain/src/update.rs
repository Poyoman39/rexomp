//! Self-update (§20.3): the policy, pure, behind the [`Updater`] port. Only the
//! binary wires the real updater (axoupdater and the dist install receipt).

use std::cmp::Ordering;
use std::fmt;

use crate::ports::PortResult;

const REPO: &str = "https://github.com/Poyoman39/rexomp";

/// A semver version, ordered by semver precedence (build metadata ignored).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pre: Vec<Ident>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Ident {
    Num(u64),
    Alpha(String),
}

impl Version {
    pub const fn release(major: u64, minor: u64, patch: u64) -> Version {
        Version {
            major,
            minor,
            patch,
            pre: Vec::new(),
        }
    }

    /// `1.2.3`, `v1.2.3`, `1.0.0-rc.1`, `1.0.0+build`; `None` otherwise.
    pub fn parse(text: &str) -> Option<Version> {
        let text = text.trim();
        let text = text.strip_prefix('v').unwrap_or(text);
        let text = text.split_once('+').map_or(text, |(version, _)| version);
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (text, None),
        };
        let mut numbers = core.split('.').map(|n| {
            (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                .then(|| n.parse().ok())
                .flatten()
        });
        let (Some(Some(major)), Some(Some(minor)), Some(Some(patch)), None) = (
            numbers.next(),
            numbers.next(),
            numbers.next(),
            numbers.next(),
        ) else {
            return None;
        };
        let pre = match pre {
            None => Vec::new(),
            Some(pre) => pre
                .split('.')
                .map(|part| match part.parse() {
                    _ if part.is_empty() => None,
                    Ok(n) if part.bytes().all(|b| b.is_ascii_digit()) => Some(Ident::Num(n)),
                    _ => Some(Ident::Alpha(part.to_owned())),
                })
                .collect::<Option<_>>()?,
        };
        Some(Version {
            major,
            minor,
            patch,
            pre,
        })
    }

    pub fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Version) -> Ordering {
        let core =
            (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch));
        core.then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => {
                for (a, b) in self.pre.iter().zip(&other.pre) {
                    let order = match (a, b) {
                        (Ident::Num(a), Ident::Num(b)) => a.cmp(b),
                        (Ident::Num(_), Ident::Alpha(_)) => Ordering::Less,
                        (Ident::Alpha(_), Ident::Num(_)) => Ordering::Greater,
                        (Ident::Alpha(a), Ident::Alpha(b)) => a.cmp(b),
                    };
                    if order != Ordering::Equal {
                        return order;
                    }
                }
                self.pre.len().cmp(&other.pre.len())
            }
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Version) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        for (i, ident) in self.pre.iter().enumerate() {
            f.write_str(if i == 0 { "-" } else { "." })?;
            match ident {
                Ident::Num(n) => write!(f, "{n}")?,
                Ident::Alpha(s) => f.write_str(s)?,
            }
        }
        Ok(())
    }
}

/// Which releases a running version follows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Channel {
    /// The newest release, pre-releases excluded.
    Stable,
    /// The newest release, pre-releases included: rc.2, rc.3, then the final release.
    Prerelease,
}

impl Channel {
    pub fn of(running: &Version) -> Channel {
        if running.is_prerelease() {
            Channel::Prerelease
        } else {
            Channel::Stable
        }
    }
}

/// The dist install receipt, as it stands for this binary.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Receipt {
    /// This binary was installed by the dist installer: it can update itself.
    Ours,
    /// No receipt (`cargo install`, a dev build): no self-update.
    Missing,
    /// The receipt belongs to another copy, installed under `prefix`.
    Other {
        prefix: String,
    },
    Homebrew,
}

/// The self-update port: the install receipt (local) and the releases (network).
pub trait Updater {
    fn receipt(&mut self) -> Receipt;
    /// The newest release on `channel`, `None` when there is none.
    fn latest(&mut self, channel: Channel) -> PortResult<Option<Version>>;
    /// Installs `version` in place of this binary through the receipt's installer.
    fn install(&mut self, version: &Version) -> PortResult<()>;
}

/// What a launch knows, without any network call.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LaunchInput {
    /// A person launched it: a TTY on stdin and no `REXOMP_ROLE` (agents never update).
    pub interactive: bool,
    /// `update.auto` in the config.
    pub auto: bool,
    /// `REXOMP_NO_UPDATE` is set.
    pub no_update_env: bool,
    /// `REXOMP_UPDATED` is set: rexomp 0.x just installed this binary and re-ran it.
    pub just_updated: bool,
    /// A background update of this install is still running.
    pub in_flight: bool,
    pub receipt: Receipt,
    /// The prefix of another copy's receipt already warned about.
    pub warned: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum LaunchDecision {
    /// Start the detached background check.
    Check,
    Skip(Skip),
    /// The receipt belongs to another copy: say it once, never update.
    Warn {
        prefix: String,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Skip {
    NotInteractive,
    OptedOut,
    JustUpdated,
    InFlight,
    NoReceipt,
    AlreadyWarned,
    Homebrew,
}

/// What an update run did.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Outcome {
    UpToDate { latest: Option<Version> },
    Updated { from: Version, to: Version },
    NoReceipt,
    OtherReceipt { prefix: String },
    Homebrew,
}

pub struct SelfUpdate;

impl SelfUpdate {
    /// Every interactive launch checks (like 0.x); one background run at a time.
    /// A background run that is still going after this gives up (the launch never waits on it).
    pub const BACKGROUND_DEADLINE_MS: u64 = 5 * 60 * 1000;

    /// At launch: whether to start a background check. Never touches the network.
    pub fn at_launch(input: &LaunchInput) -> LaunchDecision {
        if !input.interactive {
            return LaunchDecision::Skip(Skip::NotInteractive);
        }
        if !input.auto || input.no_update_env {
            return LaunchDecision::Skip(Skip::OptedOut);
        }
        if input.just_updated {
            return LaunchDecision::Skip(Skip::JustUpdated);
        }
        match &input.receipt {
            Receipt::Missing => LaunchDecision::Skip(Skip::NoReceipt),
            Receipt::Homebrew => LaunchDecision::Skip(Skip::Homebrew),
            Receipt::Other { prefix } if input.warned.as_ref() == Some(prefix) => {
                LaunchDecision::Skip(Skip::AlreadyWarned)
            }
            Receipt::Other { prefix } => LaunchDecision::Warn {
                prefix: prefix.clone(),
            },
            Receipt::Ours if input.in_flight => LaunchDecision::Skip(Skip::InFlight),
            Receipt::Ours => LaunchDecision::Check,
        }
    }

    /// One update run (`rexomp update`, in the foreground or the background): the running
    /// version's channel, and never a downgrade or a reinstall of the same version.
    pub fn run(updater: &mut dyn Updater, running: &Version) -> PortResult<Outcome> {
        match updater.receipt() {
            Receipt::Missing => return Ok(Outcome::NoReceipt),
            Receipt::Other { prefix } => return Ok(Outcome::OtherReceipt { prefix }),
            Receipt::Homebrew => return Ok(Outcome::Homebrew),
            Receipt::Ours => {}
        }
        let latest = updater.latest(Channel::of(running))?;
        match latest {
            Some(to) if to > *running => {
                updater.install(&to)?;
                Ok(Outcome::Updated {
                    from: running.clone(),
                    to,
                })
            }
            latest => Ok(Outcome::UpToDate { latest }),
        }
    }

    /// The installer of the running version's channel: a pre-release names its own tag, since
    /// GitHub's `latest` never points at a pre-release.
    pub fn installer_url(running: &Version) -> String {
        if running.is_prerelease() {
            format!("{REPO}/releases/download/v{running}/rexomp-installer.sh")
        } else {
            format!("{REPO}/releases/latest/download/rexomp-installer.sh")
        }
    }

    pub fn install_line(running: &Version) -> String {
        format!(
            "curl --proto '=https' --tlsv1.2 -LsSf {} | sh",
            Self::installer_url(running)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::PortError;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn versions_order_by_semver_precedence() {
        let ordered = [
            "0.16.0",
            "1.0.0-alpha",
            "1.0.0-rc.1",
            "1.0.0-rc.2",
            "1.0.0-rc.10",
            "1.0.0",
            "1.0.1",
            "1.1.0",
        ];
        for pair in ordered.windows(2) {
            assert!(v(pair[0]) < v(pair[1]), "{} < {}", pair[0], pair[1]);
        }
        assert_eq!(v("v1.0.0+build.5"), v("1.0.0"));
        assert_eq!(v("1.0.0-rc.1").to_string(), "1.0.0-rc.1");
        for bad in ["", "1.0", "1.0.0.0", "1.x.0", "1.0.0-", "1.0.0-rc..1"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_prerelease_follows_prereleases_and_a_release_only_releases() {
        assert_eq!(Channel::of(&v("1.0.0-rc.1")), Channel::Prerelease);
        assert_eq!(Channel::of(&v("1.0.0")), Channel::Stable);
    }

    #[test]
    fn the_rc_installer_names_its_own_tag() {
        assert_eq!(
            SelfUpdate::installer_url(&v("1.0.0-rc.1")),
            "https://github.com/Poyoman39/rexomp/releases/download/v1.0.0-rc.1/rexomp-installer.sh"
        );
        assert!(SelfUpdate::installer_url(&v("1.0.0")).contains("/releases/latest/download/"));
    }

    struct FakeUpdater {
        receipt: Receipt,
        latest: PortResult<Option<Version>>,
        asked: Vec<Channel>,
        installed: Vec<Version>,
    }

    impl FakeUpdater {
        fn new(receipt: Receipt, latest: Option<&str>) -> FakeUpdater {
            FakeUpdater {
                receipt,
                latest: Ok(latest.map(v)),
                asked: Vec::new(),
                installed: Vec::new(),
            }
        }
    }

    impl Updater for FakeUpdater {
        fn receipt(&mut self) -> Receipt {
            self.receipt.clone()
        }
        fn latest(&mut self, channel: Channel) -> PortResult<Option<Version>> {
            self.asked.push(channel);
            self.latest.clone()
        }
        fn install(&mut self, version: &Version) -> PortResult<()> {
            self.installed.push(version.clone());
            Ok(())
        }
    }

    #[test]
    fn an_rc_updates_to_the_next_rc_then_to_the_release() {
        let mut updater = FakeUpdater::new(Receipt::Ours, Some("1.0.0-rc.2"));
        let outcome = SelfUpdate::run(&mut updater, &v("1.0.0-rc.1")).unwrap();
        assert_eq!(
            outcome,
            Outcome::Updated {
                from: v("1.0.0-rc.1"),
                to: v("1.0.0-rc.2")
            }
        );
        assert_eq!(updater.asked, [Channel::Prerelease]);

        let mut updater = FakeUpdater::new(Receipt::Ours, Some("1.0.0"));
        SelfUpdate::run(&mut updater, &v("1.0.0-rc.3")).unwrap();
        assert_eq!(updater.installed, [v("1.0.0")]);

        let mut updater = FakeUpdater::new(Receipt::Ours, Some("1.0.1"));
        SelfUpdate::run(&mut updater, &v("1.0.0")).unwrap();
        assert_eq!(updater.asked, [Channel::Stable]);
    }

    #[test]
    fn never_downgrades_nor_reinstalls() {
        for latest in [Some("1.0.0-rc.1"), Some("0.16.0"), Some("1.0.0-rc.2"), None] {
            let mut updater = FakeUpdater::new(Receipt::Ours, latest);
            let outcome = SelfUpdate::run(&mut updater, &v("1.0.0-rc.2")).unwrap();
            assert!(matches!(outcome, Outcome::UpToDate { .. }), "{latest:?}");
            assert!(updater.installed.is_empty());
        }
    }

    #[test]
    fn without_our_receipt_nothing_is_fetched() {
        for receipt in [
            Receipt::Missing,
            Receipt::Other {
                prefix: "/opt/rexomp".to_owned(),
            },
        ] {
            let mut updater = FakeUpdater::new(receipt.clone(), Some("9.0.0"));
            let outcome = SelfUpdate::run(&mut updater, &v("1.0.0")).unwrap();
            assert!(matches!(
                outcome,
                Outcome::NoReceipt | Outcome::OtherReceipt { .. }
            ));
            assert!(updater.asked.is_empty() && updater.installed.is_empty());
        }
    }

    #[test]
    fn a_homebrew_install_never_updates_itself() {
        let input = LaunchInput {
            receipt: Receipt::Homebrew,
            ..launch()
        };
        assert_eq!(
            SelfUpdate::at_launch(&input),
            LaunchDecision::Skip(Skip::Homebrew)
        );
        let mut updater = FakeUpdater::new(Receipt::Homebrew, Some("9.0.0"));
        let outcome = SelfUpdate::run(&mut updater, &v("1.0.0")).unwrap();
        assert_eq!(outcome, Outcome::Homebrew);
        assert!(updater.asked.is_empty() && updater.installed.is_empty());
    }

    #[test]
    fn a_network_error_is_reported_not_installed() {
        let mut updater = FakeUpdater::new(Receipt::Ours, None);
        updater.latest = Err(PortError::Refused("offline".to_owned()));
        assert!(SelfUpdate::run(&mut updater, &v("1.0.0")).is_err());
        assert!(updater.installed.is_empty());
    }

    fn launch() -> LaunchInput {
        LaunchInput {
            interactive: true,
            auto: true,
            no_update_env: false,
            just_updated: false,
            in_flight: false,
            receipt: Receipt::Ours,
            warned: None,
        }
    }

    #[test]
    fn every_launch_checks_when_nothing_holds_it_back() {
        assert_eq!(SelfUpdate::at_launch(&launch()), LaunchDecision::Check);
    }

    #[test]
    fn opt_outs_and_agents_skip() {
        let cases = [
            (
                LaunchInput {
                    auto: false,
                    ..launch()
                },
                Skip::OptedOut,
            ),
            (
                LaunchInput {
                    no_update_env: true,
                    ..launch()
                },
                Skip::OptedOut,
            ),
            (
                LaunchInput {
                    interactive: false,
                    ..launch()
                },
                Skip::NotInteractive,
            ),
            (
                LaunchInput {
                    just_updated: true,
                    ..launch()
                },
                Skip::JustUpdated,
            ),
            (
                LaunchInput {
                    in_flight: true,
                    ..launch()
                },
                Skip::InFlight,
            ),
            (
                LaunchInput {
                    receipt: Receipt::Missing,
                    ..launch()
                },
                Skip::NoReceipt,
            ),
        ];
        for (input, skip) in cases {
            assert_eq!(SelfUpdate::at_launch(&input), LaunchDecision::Skip(skip));
        }
    }

    #[test]
    fn another_copys_receipt_is_warned_about_once() {
        let other = LaunchInput {
            receipt: Receipt::Other {
                prefix: "/opt".to_owned(),
            },
            ..launch()
        };
        assert_eq!(
            SelfUpdate::at_launch(&other),
            LaunchDecision::Warn {
                prefix: "/opt".to_owned()
            }
        );
        let warned = LaunchInput {
            warned: Some("/opt".to_owned()),
            ..other.clone()
        };
        assert_eq!(
            SelfUpdate::at_launch(&warned),
            LaunchDecision::Skip(Skip::AlreadyWarned)
        );
        let moved = LaunchInput {
            warned: Some("/elsewhere".to_owned()),
            ..other
        };
        assert!(matches!(
            SelfUpdate::at_launch(&moved),
            LaunchDecision::Warn { .. }
        ));
    }
}
