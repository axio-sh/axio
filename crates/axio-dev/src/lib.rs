//! `ax-dev` builds axio from main or a pull request and runs that binary.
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
ax-dev runs a dev build of axio.

Usage:
    ax-dev --pick       choose main, a pull request, several combined, a previous build, or the release
    ax-dev --status     show the build that is running, and where its settings live
    ax-dev --update     build the current head of the chosen source, and
                        rebuild ax-dev itself when main changed it
    ax-dev --help       show this help
    ax-dev [args...]    run the chosen build; arguments pass through

Picking a pull request approves that exact commit. When a later check finds
new commits, ax-dev prints a notice and does not build them:
    ax-dev: #173 has new commits (abc1234); run ax-dev --update to build them
--update builds that new commit. Main may still update in the background,
preferring a checksummed -dev prerelease when its commit is still main's
head, and building main locally when main has moved past it.
A merged or closed pull request falls back to main once that main build is
installed. Until then, ax-dev keeps running the pull request build.
"
}

#[cfg(test)]
mod tests {
    #[test]
    fn help_pins_a_pull_request_to_the_commit_that_was_picked() {
        let help = super::usage();
        assert!(help.contains("exact commit"));
        assert!(
            help.contains(
                "ax-dev: #173 has new commits (abc1234); run ax-dev --update to build them"
            )
        );
        assert!(help.contains("Main may still update in the background"));
        assert!(help.contains("keeps running the pull request build"));
        assert!(!help.contains("next launch uses the new"));
    }
}
