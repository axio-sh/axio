//! `ax-dev` builds axio from main or a pull request and runs that binary.
//! The release `axio` is a different crate; this one is not a default member.

pub mod check;
pub mod compile;
pub mod download;
pub mod git;
pub mod github;
pub mod hash;
pub mod keys;
pub mod merge;
pub mod paths;
pub mod picker;
pub mod state;
