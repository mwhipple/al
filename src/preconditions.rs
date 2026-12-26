//! Establish the execution preconditions a session needs before it can act.
//!
//! Every session begins by re-deriving the same handful of facts by hand:
//! where it is, which branch it is on, whether the tree is dirty, which
//! issue-tracker CLI it can use, and which repository it is working in. None
//! of that requires judgement - it is pure fact-gathering - yet each pass
//! through it costs a model turn, because the model composes the command,
//! receives the output, and then interprets it.
//!
//! This module computes those facts directly so they can be placed in the
//! initial context instead of being rediscovered per session. The three items
//! are:
//!
//! 1. the working directory, its git branch, and its dirty/clean state;
//! 2. which issue-tracker CLI is present, and whether it is authenticated;
//! 3. the repository and project identifiers discoverable from the environment.
//!
//! The items are gathered independently and each is reported as unknown on its
//! own when it cannot be determined. A missing `git`, an unauthenticated CLI,
//! or a directory that is not a repository therefore degrades one item rather
//! than the whole preflight, and never fails the start of a session.
//!
//! Collection is deliberately confined to the environment. It consults no
//! provider, loads no model, and makes no inference request, which is what
//! makes it possible to produce these facts without spending a model turn.
//! The [Probe] seam exists for that reason as much as for testability: it is
//! the only thing collection reaches outside the process.
//!
//! The repository identifier is the *code* repository, derived from the
//! `origin` remote. It is not the model repository named in the harness
//! configuration, which is a HuggingFace coordinate describing weights rather
//! than a place to commit.

use std::path::PathBuf;
use std::process::Command;

/// The issue-tracker CLIs consulted, in preference order.
const TRACKER_CLIS: [&str; 3] = ["gh", "hub", "glab"];

/// Rendered in place of any value that could not be determined.
const UNKNOWN: &str = "unknown";

/// The working directory, its git branch, and whether it is dirty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    /// The directory the session is running in.
    pub directory: String,
    /// The branch currently checked out.
    pub branch: String,
    /// Whether the working tree carries uncommitted changes.
    pub dirty: bool,
}

/// Which issue-tracker CLI is present, and whether it is authenticated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tracker {
    /// The CLI that was found on `PATH`.
    pub cli: String,
    /// Whether that CLI is authenticated, where that is determinable.
    pub authenticated: Option<bool>,
}

/// The repository and project identifiers discoverable from the environment.
///
/// Each identifier is determined on its own, so one being absent says nothing
/// about the other.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Identifiers {
    /// The code repository, derived from the `origin` remote.
    pub repository: Option<String>,
    /// The project identifier, when any environment source carries one.
    pub project: Option<String>,
}

/// The three execution preconditions.
///
/// Each item is independently determined, so an item that cannot be established
/// is absent while the others are still reported.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Preconditions {
    /// The working directory, branch, and dirty state.
    pub workspace: Option<Workspace>,
    /// The issue-tracker CLI in use and its authentication state.
    pub tracker: Option<Tracker>,
    /// The repository and project identifiers.
    pub identifiers: Identifiers,
}

/// The external facts the preconditions consult.
///
/// This is the whole of collection's reach outside the process. Keeping it this
/// narrow is what makes collection a pure function of the environment, and it
/// is also what allows collection to be exercised without depending on `git` or
/// `gh` being installed.
pub trait Probe {
    /// The current working directory.
    fn current_dir(&mut self) -> Option<PathBuf>;

    /// Whether `program` is present on `PATH`.
    fn present(&mut self, program: &str) -> bool;

    /// Run `program` with `args`, returning trimmed stdout on success.
    ///
    /// A non-zero exit is reported as `None` rather than as an error, so a
    /// failing probe degrades the item it was asked about.
    fn output(&mut self, program: &str, args: &[&str]) -> Option<String>;
}

/// Consult the real environment.
pub struct SystemProbe;

impl Probe for SystemProbe {
    fn current_dir(&mut self) -> Option<PathBuf> {
        std::env::current_dir().ok()
    }

    fn present(&mut self, program: &str) -> bool {
        let Some(paths) = std::env::var_os("PATH") else {
            return false;
        };
        std::env::split_paths(&paths).any(|directory| directory.join(program).is_file())
    }

    fn output(&mut self, program: &str, args: &[&str]) -> Option<String> {
        let output = Command::new(program).args(args).output().ok()?;
        if !output.status.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }
}

/// Gather the execution preconditions from the environment.
///
/// This consults no provider and loads no model, so producing it consumes no
/// model turn.
pub fn collect(probe: &mut dyn Probe) -> Preconditions {
    Preconditions {
        workspace: collect_workspace(probe),
        tracker: collect_tracker(probe),
        identifiers: collect_identifiers(probe),
    }
}

/// Gather the preconditions from the real environment.
pub fn collect_from_environment() -> Preconditions {
    collect(&mut SystemProbe)
}

/// Establish the working directory, branch, and dirty state.
///
/// A directory that is not a repository, or a missing `git`, leaves the whole
/// item undetermined rather than partially reported: the three fields describe
/// one place, and a branch without a directory says nothing useful.
fn collect_workspace(probe: &mut dyn Probe) -> Option<Workspace> {
    let directory = probe.current_dir()?;
    let branch = probe.output("git", &["rev-parse", "--abbrev-ref", "HEAD"])?;
    let porcelain = probe.output("git", &["status", "--porcelain"])?;
    Some(Workspace {
        directory: directory.display().to_string(),
        branch,
        dirty: !porcelain.trim().is_empty(),
    })
}

/// Establish which issue-tracker CLI is present and whether it is authenticated.
///
/// Authentication is only determinable for `gh`, whose `auth status` reads
/// local configuration and keyring without a network round trip. For the other
/// CLIs the presence is reported and the authentication state is left unknown.
fn collect_tracker(probe: &mut dyn Probe) -> Option<Tracker> {
    let cli = TRACKER_CLIS.iter().copied().find(|cli| probe.present(cli))?;
    let authenticated = match cli {
        "gh" => probe.output("gh", &["auth", "status"]).map(|_| true),
        _ => None,
    };
    Some(Tracker { cli: cli.to_string(), authenticated })
}

/// Establish the repository and project identifiers.
///
/// The project identifier has no environment source in the current setup, so
/// it is reported as unknown rather than resolved through an API call, which
/// would be a different thing from environment discovery.
fn collect_identifiers(probe: &mut dyn Probe) -> Identifiers {
    Identifiers {
        repository: probe
            .output("git", &["config", "--get", "remote.origin.url"])
            .as_deref()
            .and_then(parse_repository),
        project: None,
    }
}

/// Extract an `owner/repo` identifier from a git remote URL.
///
/// Both the scp-like and URL forms are accepted, and the trailing `.git` is
/// optional. The owner and repository are taken as the last two path segments,
/// which is what survives dropping the scheme and host from either form.
fn parse_repository(url: &str) -> Option<String> {
    let path = url.trim().trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let path = match path.split_once("://") {
        Some((_, rest)) => rest,
        None => path,
    };
    let path = match path.split_once(':') {
        Some((_, rest)) => rest,
        None => path,
    };
    let segments: Vec<&str> = path.split('/').filter(|segment| !segment.is_empty()).collect();
    match segments.len() {
        0..=1 => None,
        _ => Some(format!(
            "{}/{}",
            segments[segments.len() - 2],
            segments[segments.len() - 1]
        )),
    }
}

/// Render the preconditions as a stable structured block.
///
/// The shape is constant: every item and every field is always present, with
/// `unknown` standing in for anything that could not be determined. That keeps
/// the block comparable across sessions and means an undetermined item is never
/// silently omitted, which would otherwise read as though it had been checked.
pub fn render(preconditions: &Preconditions) -> String {
    let workspace = match &preconditions.workspace {
        Some(workspace) => format!(
            "directory={} branch={} dirty={}",
            workspace.directory, workspace.branch, workspace.dirty
        ),
        None => format!("directory={UNKNOWN} branch={UNKNOWN} dirty={UNKNOWN}"),
    };

    let cli = preconditions
        .tracker
        .as_ref()
        .map(|tracker| tracker.cli.as_str())
        .unwrap_or(UNKNOWN);

    let authenticated = preconditions
        .tracker
        .as_ref()
        .and_then(|tracker| tracker.authenticated)
        .map(|authenticated| authenticated.to_string())
        .unwrap_or_else(|| UNKNOWN.to_string());

    let repository = preconditions.identifiers.repository.as_deref().unwrap_or(UNKNOWN);
    let project = preconditions.identifiers.project.as_deref().unwrap_or(UNKNOWN);

    let header = "## Execution preconditions\n\n\
        These were computed deterministically at startup. They are facts about \
        the environment rather than suggestions, and they do not need to be \
        re-derived by probing.\n";

    format!(
        "{header}\n\
         - workspace: {workspace}\n\
         - tracker: cli={cli} authenticated={authenticated}\n\
         - identifiers: repository={repository} project={project}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A probe whose answers are supplied rather than observed.
    ///
    /// Collection reaches the outside world only through [Probe], so answering
    /// from a table exercises the same code path as the real environment while
    /// keeping the tests independent of whether `git` or `gh` is installed.
    struct StubProbe {
        directory: Option<PathBuf>,
        present: Vec<String>,
        outputs: Vec<(String, Option<String>)>,
    }

    impl StubProbe {
        fn new() -> Self {
            Self { directory: None, present: Vec::new(), outputs: Vec::new() }
        }

        fn with_directory(mut self, directory: &str) -> Self {
            self.directory = Some(PathBuf::from(directory));
            self
        }

        fn with_present(mut self, program: &str) -> Self {
            self.present.push(program.to_string());
            self
        }

        fn with_output(mut self, command: &str, output: Option<&str>) -> Self {
            self.outputs.push((command.to_string(), output.map(str::to_string)));
            self
        }
    }

    impl Probe for StubProbe {
        fn current_dir(&mut self) -> Option<PathBuf> {
            self.directory.clone()
        }

        fn present(&mut self, program: &str) -> bool {
            self.present.iter().any(|present| present == program)
        }

        fn output(&mut self, program: &str, args: &[&str]) -> Option<String> {
            let command = format!("{program} {}", args.join(" "));
            self.outputs
                .iter()
                .find(|(known, _)| *known == command)
                .and_then(|(_, output)| output.clone())
        }
    }

    /// The item names a rendered block covers, in order.
    fn rendered_items(rendered: &str) -> Vec<String> {
        rendered
            .lines()
            .filter_map(|line| line.strip_prefix("- "))
            .map(|line| line.split(':').next().unwrap_or("").to_string())
            .collect()
    }

    #[test]
    fn an_item_that_cannot_be_determined_is_reported_as_unknown_alone() {
        let mut probe = StubProbe::new().with_present("gh").with_output("gh auth status", Some("Logged in"));

        let preconditions = collect(&mut probe);

        assert!(
            preconditions.workspace.is_none(),
            "with no directory available the workspace cannot be established"
        );
        assert_eq!(
            preconditions.tracker.as_ref().map(|tracker| tracker.cli.as_str()),
            Some("gh"),
            "an item that can be determined must still be reported"
        );
        assert_eq!(
            preconditions.tracker.as_ref().and_then(|tracker| tracker.authenticated),
            Some(true)
        );

        let rendered = render(&preconditions);
        assert!(
            rendered.contains("directory=unknown"),
            "the undetermined item must be reported as unknown rather than omitted"
        );
        assert!(
            rendered.contains("cli=gh"),
            "the determined item must survive an undetermined sibling"
        );
    }

    #[test]
    fn the_block_always_covers_all_three_items_in_a_stable_shape() {
        let mut nothing = StubProbe::new();
        let mut everything = StubProbe::new()
            .with_directory("/repo")
            .with_present("gh")
            .with_output("gh auth status", Some("Logged in"))
            .with_output("git rev-parse --abbrev-ref HEAD", Some("main"))
            .with_output("git status --porcelain", Some(""))
            .with_output("git config --get remote.origin.url", Some("git@github.com:mwhipple/al.git"));

        let nothing_rendered = render(&collect(&mut nothing));
        let everything_rendered = render(&collect(&mut everything));

        assert_eq!(
            rendered_items(&nothing_rendered),
            rendered_items(&everything_rendered),
            "the shape of the block must not depend on what was determined"
        );
        assert_eq!(
            rendered_items(&everything_rendered),
            vec!["workspace", "tracker", "identifiers"],
            "all three items must be covered by the single block"
        );
    }

    #[test]
    fn collection_is_a_pure_function_of_the_environment() {
        let collect_stubbed = || {
            let mut probe = StubProbe::new()
                .with_directory("/repo")
                .with_present("gh")
                .with_output("gh auth status", Some("Logged in"))
                .with_output("git rev-parse --abbrev-ref HEAD", Some("main"))
                .with_output("git status --porcelain", Some(" M src/main.rs"))
                .with_output("git config --get remote.origin.url", Some("https://github.com/mwhipple/al.git"));
            collect(&mut probe)
        };

        let preconditions = collect_stubbed();

        assert_eq!(preconditions, collect_stubbed(), "the same environment must yield the same preconditions");
        assert_eq!(
            preconditions.workspace.as_ref().map(|workspace| workspace.dirty),
            Some(true),
            "a non-empty porcelain status means the tree is dirty"
        );
        assert_eq!(
            preconditions.identifiers.repository.as_deref(),
            Some("mwhipple/al")
        );
    }

    #[test]
    fn collection_succeeds_without_any_external_program() {
        let mut probe = StubProbe::new();

        let rendered = render(&collect(&mut probe));

        assert!(
            rendered.contains("directory=unknown")
                && rendered.contains("cli=unknown")
                && rendered.contains("repository=unknown"),
            "with nothing available every item degrades to unknown rather than failing"
        );
    }

    #[test]
    fn the_project_identifier_is_reported_as_unknown_when_nothing_supplies_it() {
        let mut probe =
            StubProbe::new().with_output("git config --get remote.origin.url", Some("https://github.com/mwhipple/al.git"));

        let preconditions = collect(&mut probe);

        assert_eq!(preconditions.identifiers.repository.as_deref(), Some("mwhipple/al"));
        assert_eq!(preconditions.identifiers.project, None, "no environment source carries a project identifier");
        assert!(render(&preconditions).contains("project=unknown"));
    }

    #[test]
    fn the_repository_identifier_is_derived_from_the_origin_remote() {
        for (url, expected) in [
            ("git@github.com:mwhipple/al.git", "mwhipple/al"),
            ("git@github.com:mwhipple/al", "mwhipple/al"),
            ("https://github.com/mwhipple/al.git", "mwhipple/al"),
            ("https://github.com/mwhipple/al", "mwhipple/al"),
        ] {
            assert_eq!(parse_repository(url), Some(expected.to_string()), "for {url}");
        }
    }

    #[test]
    fn a_remote_url_that_names_no_repository_yields_no_identifier() {
        assert_eq!(parse_repository(""), None);
        assert_eq!(parse_repository("https://github.com/"), None);
    }

    #[test]
    fn the_real_environment_produces_a_block_of_the_same_shape() {
        let rendered = render(&collect_from_environment());

        assert_eq!(
            rendered_items(&rendered),
            vec!["workspace", "tracker", "identifiers"],
            "the preconditions gathered from the real environment must cover all three items"
        );
    }
}
