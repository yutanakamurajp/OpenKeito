//! The versions of the model format: the one place that knows them.
//!
//! A model declares its version in the `version` field as text ("0.24").
//! The program compares versions only as [`FormatVersion`] values, never as
//! text: "0.10" is later than "0.9". [`SUPPORTED`] lists every version this
//! crate reads, oldest first; a model of an older version is also a valid
//! model of every newer one, except for the rules of [`VersionRule`], which
//! changed what a model that does not write a field means
//! (`crate::migrate` keeps them).
//!
//! A new version is added in `supported_versions!` below; the steps are in
//! CONTRIBUTING.md ("A new format version").

use std::fmt;
use std::str::FromStr;

/// A version of the model format, `major.minor` ("0.24").
///
/// Versions are ordered by number: `0.9 < 0.10 < 0.24`. A value need not be
/// a supported version ([`FormatVersion::is_supported`]): parsing "0.25"
/// gives one that is not.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct FormatVersion {
    pub major: u16,
    pub minor: u16,
}

/// Declares every supported version once: the constants `V0_1` ..., the
/// table [`SUPPORTED`] and its text `NAMES`. The last one is the current
/// version.
macro_rules! supported_versions {
    ($($name:ident = ($major:literal, $minor:literal)),+ $(,)?) => {
        impl FormatVersion {
            $(
                #[doc = concat!("Format version \"", $major, ".", $minor, "\".")]
                pub const $name: FormatVersion = FormatVersion::new($major, $minor);
            )+
        }

        /// Every version this crate reads, oldest first.
        pub const SUPPORTED: [FormatVersion; [$($major),+].len()] =
            [$(FormatVersion::$name),+];

        /// The text of every supported version, in the order of [`SUPPORTED`].
        pub(crate) const NAMES: [&str; SUPPORTED.len()] = [$(concat!($major, ".", $minor)),+];
    };
}

supported_versions!(
    V0_1 = (0, 1),
    V0_2 = (0, 2),
    V0_3 = (0, 3),
    V0_4 = (0, 4),
    V0_5 = (0, 5),
    V0_6 = (0, 6),
    V0_7 = (0, 7),
    V0_8 = (0, 8),
    V0_9 = (0, 9),
    V0_10 = (0, 10),
    V0_11 = (0, 11),
    V0_12 = (0, 12),
    V0_13 = (0, 13),
    V0_14 = (0, 14),
    V0_15 = (0, 15),
    V0_16 = (0, 16),
    V0_17 = (0, 17),
    V0_18 = (0, 18),
    V0_19 = (0, 19),
    V0_20 = (0, 20),
    V0_21 = (0, 21),
    V0_22 = (0, 22),
    V0_23 = (0, 23),
    V0_24 = (0, 24),
);

impl FormatVersion {
    /// The current version: what a new model declares, and the newest one
    /// this crate reads.
    pub const CURRENT: FormatVersion = SUPPORTED[SUPPORTED.len() - 1];

    /// The oldest supported version. A model whose version is not supported
    /// (E101) is read by its rules.
    pub const FIRST: FormatVersion = SUPPORTED[0];

    pub const fn new(major: u16, minor: u16) -> FormatVersion {
        FormatVersion { major, minor }
    }

    /// Reads the text of a version: two whole numbers in decimal joined by
    /// '.', without signs, spaces or leading zeros ("0.10", not "0.010" or
    /// " 0.10"). Whether it is supported is not checked.
    pub fn parse(text: &str) -> Result<FormatVersion, ParseVersionError> {
        let error = || ParseVersionError {
            text: text.to_string(),
        };
        let (major, minor) = text.split_once('.').ok_or_else(error)?;
        let number = |part: &str| -> Option<u16> {
            let canonical = !part.is_empty()
                && part.bytes().all(|b| b.is_ascii_digit())
                && (part == "0" || !part.starts_with('0'));
            if canonical {
                part.parse().ok()
            } else {
                None
            }
        };
        match (number(major), number(minor)) {
            (Some(major), Some(minor)) => Ok(FormatVersion { major, minor }),
            _ => Err(error()),
        }
    }

    /// The supported version written as `text`, or `None` for text that is
    /// not one ("0.25", "0.010", "latest").
    pub fn supported(text: &str) -> Option<FormatVersion> {
        FormatVersion::parse(text).ok().filter(|v| v.is_supported())
    }

    /// True when this crate reads models of this version.
    pub const fn is_supported(self) -> bool {
        self.index().is_some()
    }

    /// The text of a supported version, as a model writes it; `None` for
    /// one that is not supported.
    pub const fn as_str(self) -> Option<&'static str> {
        match self.index() {
            Some(i) => Some(NAMES[i]),
            None => None,
        }
    }

    /// The text of a supported version, for the constants of the crate.
    /// Panics (at compile time there) for one that is not supported.
    pub(crate) const fn name(self) -> &'static str {
        match self.as_str() {
            Some(text) => text,
            None => panic!("not a supported format version"),
        }
    }

    /// The supported version before this one; `None` for the first one or
    /// one that is not supported.
    pub fn previous(self) -> Option<FormatVersion> {
        let i = self.index()?;
        i.checked_sub(1).map(|k| SUPPORTED[k])
    }

    /// The supported version after this one; `None` for the current one or
    /// one that is not supported.
    pub fn next(self) -> Option<FormatVersion> {
        let i = self.index()?;
        SUPPORTED.get(i + 1).copied()
    }

    /// True when a model of this version follows `rule`.
    pub const fn follows(self, rule: VersionRule) -> bool {
        let since = rule.since();
        self.major > since.major || (self.major == since.major && self.minor >= since.minor)
    }

    /// The position in [`SUPPORTED`].
    const fn index(self) -> Option<usize> {
        let mut i = 0;
        while i < SUPPORTED.len() {
            if SUPPORTED[i].major == self.major && SUPPORTED[i].minor == self.minor {
                return Some(i);
            }
            i += 1;
        }
        None
    }
}

impl fmt::Display for FormatVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

impl FromStr for FormatVersion {
    type Err = ParseVersionError;

    fn from_str(text: &str) -> Result<FormatVersion, ParseVersionError> {
        FormatVersion::parse(text)
    }
}

/// Text that is not a format version ([`FormatVersion::parse`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseVersionError {
    pub text: String,
}

impl fmt::Display for ParseVersionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "\"{}\" is not a format version (two whole numbers joined by '.', such as \"{}\")",
            self.text,
            FormatVersion::CURRENT
        )
    }
}

impl std::error::Error for ParseVersionError {}

/// A rule of the format that changed with a version and that no field of
/// the model names: a model that leaves the matter out means one thing
/// before [`VersionRule::since`] and another from it on. Reading
/// (`crate::migrate::normalize`), validation and the solver ask the declared
/// version through [`FormatVersion::follows`]; `crate::migrate::migrate`
/// keeps the meaning of a model when it raises its version across one.
///
/// What a version adds (types and fields that an older version does not
/// have) is not a rule: validation lists it (E102).
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum VersionRule {
    /// `simulation.switching` left out is "interpolated", not "grid".
    InterpolatedSwitching,
    /// `expression` reserves the names of the functions acos, asin, floor,
    /// ceil, round and trunc, so a signal or variable of a block can no
    /// longer have them. (The comparison and logical operators that came
    /// with them have no names: they are additions, E102.)
    ExpressionLogic,
    /// The steady-state initialization also solves the dc part of the
    /// circuit (`crate::dc_part`).
    DcInitialization,
    /// The `priority` of a grid-following converter may name a control
    /// signal; before, only the fixed priorities can be written there.
    SignalAsPriority,
    /// An omitted `threshold_pu` of the virtual impedance of a
    /// grid-forming converter follows the current of the operating point
    /// (max(1, |i|)); before, it is 1.
    ThresholdFromOperatingPoint,
}

impl VersionRule {
    /// Every rule, in the order of the versions that brought them.
    pub const ALL: [VersionRule; 5] = [
        VersionRule::InterpolatedSwitching,
        VersionRule::ExpressionLogic,
        VersionRule::DcInitialization,
        VersionRule::SignalAsPriority,
        VersionRule::ThresholdFromOperatingPoint,
    ];

    /// The first version that follows the rule.
    pub const fn since(self) -> FormatVersion {
        match self {
            VersionRule::InterpolatedSwitching | VersionRule::ExpressionLogic => {
                FormatVersion::V0_10
            }
            VersionRule::DcInitialization | VersionRule::SignalAsPriority => FormatVersion::V0_16,
            VersionRule::ThresholdFromOperatingPoint => FormatVersion::V0_18,
        }
    }

    /// The rule in words.
    pub const fn description(self) -> &'static str {
        match self {
            VersionRule::InterpolatedSwitching => {
                "simulation.switching defaults to \"interpolated\" (\"grid\" before)"
            }
            VersionRule::ExpressionLogic => {
                "expression reserves the function names acos, asin, floor, ceil, round and trunc"
            }
            VersionRule::DcInitialization => {
                "the steady-state initialization also solves the dc part of the circuit"
            }
            VersionRule::SignalAsPriority => {
                "the priority of a grid_following_converter may name a control signal"
            }
            VersionRule::ThresholdFromOperatingPoint => {
                "an omitted threshold_pu of the virtual impedance of a grid_forming_converter \
                 follows the operating point (1 before)"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_versions_are_ordered_by_number_not_by_text() {
        assert!(FormatVersion::V0_9 < FormatVersion::V0_10);
        assert!(FormatVersion::V0_10 < FormatVersion::V0_24);
        assert!(SUPPORTED.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(FormatVersion::CURRENT, FormatVersion::V0_24);
        assert_eq!(FormatVersion::FIRST, FormatVersion::V0_1);
    }

    #[test]
    fn the_text_and_the_value_of_every_version_agree() {
        assert_eq!(SUPPORTED.len(), NAMES.len());
        for (v, name) in SUPPORTED.iter().zip(NAMES) {
            assert_eq!(v.to_string(), name);
            assert_eq!(v.as_str(), Some(name));
            assert_eq!(FormatVersion::parse(name), Ok(*v));
            assert_eq!(name.parse::<FormatVersion>(), Ok(*v));
            assert_eq!(FormatVersion::supported(name), Some(*v));
        }
    }

    #[test]
    fn only_the_written_form_of_a_version_is_read() {
        assert_eq!(FormatVersion::parse("0.25"), Ok(FormatVersion::new(0, 25)));
        assert_eq!(FormatVersion::supported("0.25"), None);
        assert_eq!(FormatVersion::new(0, 25).as_str(), None);
        assert_eq!(FormatVersion::new(1, 0).to_string(), "1.0");
        for text in [
            "", "0", "0.", ".1", "0.010", "00.1", "+0.1", "0.-1", " 0.1", "0.1 ", "0.1.0", "0,1",
            "v0.1", "0.99999", "latest",
        ] {
            assert!(FormatVersion::parse(text).is_err(), "{text:?}");
            assert_eq!(FormatVersion::supported(text), None, "{text:?}");
        }
        let e = FormatVersion::parse("0.010").unwrap_err();
        assert!(e.to_string().contains("\"0.010\""), "{e}");
    }

    #[test]
    fn neighbours_are_found_among_the_supported_versions() {
        assert_eq!(FormatVersion::V0_1.previous(), None);
        assert_eq!(FormatVersion::V0_10.previous(), Some(FormatVersion::V0_9));
        assert_eq!(FormatVersion::V0_9.next(), Some(FormatVersion::V0_10));
        assert_eq!(FormatVersion::CURRENT.next(), None);
        assert_eq!(FormatVersion::new(0, 25).previous(), None);
    }

    #[test]
    fn a_version_follows_the_rules_from_their_version_on() {
        for rule in VersionRule::ALL {
            let since = rule.since();
            assert!(since.is_supported(), "{rule:?}");
            assert!(since.follows(rule));
            assert!(!since.previous().unwrap().follows(rule), "{rule:?}");
            assert!(FormatVersion::CURRENT.follows(rule));
            assert!(!FormatVersion::FIRST.follows(rule));
        }
        assert!(VersionRule::ALL
            .windows(2)
            .all(|w| w[0].since() <= w[1].since()));
    }
}
