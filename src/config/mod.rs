//! Project configuration: the properties files that say what to leave out and what to call it.
//!
//! One engine reads both file names ([`ignore`]); [`glob`] is the matcher their scopes use.
//! Reading the files off disk, and the `application.yml` values their placeholders refer to,
//! belongs to `resolve::config`.

pub mod features;
pub mod glob;
pub mod ignore;

pub use features::{DEEPEST, Features, Prefs};
pub use glob::{matches, matches_any_segment, matches_route};
pub use ignore::{Attr, Decision, Kind, Rule, RuleBook, Site, Term, What};

/// The compatible file: what an Apifox Helper project already has.
pub const COMPAT_FILE: &str = ".apifox-helper.properties";

/// The native file: the same keys plus the ones only this plugin reads.
pub const NATIVE_FILE: &str = ".code2api.properties";

/// Whether a file name is one this engine reads.
pub fn is_rules_file(name: &str) -> bool {
    matches!(name, COMPAT_FILE | NATIVE_FILE)
}

/// Whether a rules file is written in the native (strict) dialect.
pub fn is_native(name: &str) -> bool {
    name == NATIVE_FILE
}
