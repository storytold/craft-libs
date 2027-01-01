//! The systems that code is compiled for, as its `cfg` attributes tell.

use syn::punctuated::Punctuated;
use syn::{Attribute, Expr, Lit, Meta, MetaList, Token};

/// A system that code is compiled for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum System {
    Windows,
    MacOs,
    /// Any of those with `cfg(unix)`.
    Unix,
}

impl System {
    /// Whether an attribute is a `cfg` that does not hold there, in a build with or without `cfg(test)`.
    fn is_left_out_by(self, attr: &Attribute, test: bool) -> bool {
        attr.path().is_ident("cfg") && attr.parse_args::<Meta>().is_ok_and(|condition| self.holds(&condition, test) == Some(false))
    }

    /// The value of a condition there, where `test` is that of `cfg(test)`; `None` when it depends on something else.
    fn holds(self, condition: &Meta, test: bool) -> Option<bool> {
        match condition {
            Meta::Path(path) if path.is_ident("windows") => Some(self == Self::Windows),
            Meta::Path(path) if path.is_ident("unix") => Some(self != Self::Windows),
            Meta::Path(path) if path.is_ident("test") => Some(test),
            Meta::NameValue(pair) => {
                let Expr::Lit(syn::ExprLit { lit: Lit::Str(value), .. }) = &pair.value else { return None };
                let value = value.value();
                if pair.path.is_ident("target_os") {
                    match self {
                        Self::Windows => Some(value == "windows"),
                        Self::MacOs => Some(value == "macos"),
                        // One of several systems.
                        Self::Unix => (value == "windows").then_some(false),
                    }
                } else if pair.path.is_ident("target_family") {
                    Some(value == if self == Self::Windows { "windows" } else { "unix" })
                } else if pair.path.is_ident("target_vendor") {
                    match self {
                        Self::MacOs => Some(value == "apple"),
                        Self::Windows if value == "apple" => Some(false),
                        Self::Windows | Self::Unix => None,
                    }
                } else {
                    None
                }
            }
            Meta::List(list) if list.path.is_ident("not") => self.holds(&list.parse_args().ok()?, test).map(|holds| !holds),
            Meta::List(list) if list.path.is_ident("all") => self.all_or_any(list, false, test),
            Meta::List(list) if list.path.is_ident("any") => self.all_or_any(list, true, test),
            _ => None,
        }
    }

    /// The value of an `all(..)` or an `any(..)`, where one condition with the value `decides` settles it.
    fn all_or_any(self, list: &MetaList, decides: bool, test: bool) -> Option<bool> {
        let conditions = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated).ok()?;
        let values: Vec<Option<bool>> = conditions.iter().map(|condition| self.holds(condition, test)).collect();
        if values.contains(&Some(decides)) {
            Some(decides)
        } else if values.contains(&None) {
            None
        } else {
            Some(!decides)
        }
    }
}

/// Which of the systems of [`System`] can compile some code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Systems {
    windows: bool,
    macos: bool,
    unix: bool,
}

/// All of them, as for code without a `cfg`.
impl Default for Systems {
    fn default() -> Self {
        Self::ALL
    }
}

impl Systems {
    /// No `cfg` leaves out a system.
    pub(crate) const ALL: Self = Self { windows: true, macos: true, unix: true };
    /// Every system is left out.
    pub(crate) const NONE: Self = Self { windows: false, macos: false, unix: false };

    /// Whether the `cfg` attributes read so far leave this system in. The code may still fail to compile there.
    pub(crate) fn has(self, system: System) -> bool {
        match system {
            System::Windows => self.windows,
            System::MacOs => self.macos,
            System::Unix => self.unix,
        }
    }

    /// Those of them that the `cfg` attributes in `attrs` do not leave out, outside tests.
    pub(crate) fn under(self, attrs: &[Attribute]) -> Self {
        self.kept(attrs, false)
    }

    /// Those of them that the `cfg` attributes in `attrs` do not leave out of the test build.
    pub(crate) fn under_tests(self, attrs: &[Attribute]) -> Self {
        self.kept(attrs, true)
    }

    fn kept(self, attrs: &[Attribute], test: bool) -> Self {
        let keeps = |system: System| self.has(system) && !attrs.iter().any(|attr| system.is_left_out_by(attr, test));
        Self { windows: keeps(System::Windows), macos: keeps(System::MacOs), unix: keeps(System::Unix) }
    }

    /// The systems in both.
    pub(crate) fn and(self, other: Self) -> Self {
        Self { windows: self.windows && other.windows, macos: self.macos && other.macos, unix: self.unix && other.unix }
    }

    /// The systems in either.
    pub(crate) fn or(self, other: Self) -> Self {
        Self { windows: self.windows || other.windows, macos: self.macos || other.macos, unix: self.unix || other.unix }
    }
}
