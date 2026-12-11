//! `axd` builds axio from main or a pull request and runs that binary.
//! The release `axio` is a different crate; this one is not a default member.

pub mod check;
pub mod compile;
pub mod download;
pub mod git;
pub mod github;
pub mod hash;
#[cfg(test)]
mod inputs;
pub mod keys;
pub mod merge;
pub mod paths;
pub mod picker;
pub mod self_update;
pub mod state;

pub fn usage() -> &'static str {
    "\
axd runs a dev build of axio.

Usage:
    axd --pick       choose main, a pull request, several combined, a previous build, or the release
    axd --pick --allow-fork, axd --update --allow-fork
                     also build pull requests from forks, locally
    axd --status     show the build that is running, and where its settings live
    axd --update     build the current head of the chosen source, and
                     rebuild axd itself when main changed it
    axd --help       show this help
    axd [args...]    run the chosen build; arguments pass through

Picking a pull request approves that exact commit. When a later check finds
new commits, axd prints a notice and does not build them:
    axd: #173 has new commits (abc1234); run axd --update to build them
--update builds that new commit. Main may still update in the background,
preferring a checksummed -dev prerelease when its commit is still main's
head, and building main locally when main has moved past it.
A merged or closed pull request falls back to main once that main build is
installed. Until then, axd keeps running the pull request build.

A pull request from a fork (its head repository is not axio-sh/axio) is not
listed and is refused. With --allow-fork it is listed as (fork: owner/repo)
and compiled here from axd's trusted clone after a warning: that runs the
fork's code, build.rs included, on this machine. A fork's CI artifact is
never downloaded, with or without the flag, since the fork controls it.
Before downloading any pull request's artifact, axd checks again that the
pull request and its CI run come from axio-sh/axio at the picked commit;
one that does not is handled as a fork is.
"
}

#[cfg(test)]
mod tests {
    #[test]
    fn help_pins_a_pull_request_to_the_commit_that_was_picked() {
        let help = super::usage();
        assert!(help.contains("exact commit"));
        assert!(
            help.contains("axd: #173 has new commits (abc1234); run axd --update to build them")
        );
        assert!(help.contains("Main may still update in the background"));
        assert!(help.contains("keeps running the pull request build"));
        assert!(!help.contains("next launch uses the new"));
    }

    #[test]
    fn help_says_forks_are_refused_and_what_allow_fork_does() {
        let help = super::usage();
        assert!(help.contains("--allow-fork"), "{help}");
        assert!(help.contains("build.rs"), "{help}");
        assert!(help.contains("never downloaded"), "{help}");
    }
}
