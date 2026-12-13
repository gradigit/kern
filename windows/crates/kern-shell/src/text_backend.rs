//! Which text backend the platform shell measures and paints with.
//!
//! The DirectWrite backend is an upgrade, not a requirement: any failure to
//! create it - a COM error, a missing font, a driver quirk - must leave the
//! editor working on the GDI path it had before. The decision is one small
//! function so the policy is testable without COM, and the chosen path is
//! carried in the value so the host can report it.

/// The text backend in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextPath {
    /// Shaped text through DirectWrite.
    DirectWrite,
    /// The GDI monospace path (also the fallback when DirectWrite cannot be
    /// created).
    Gdi,
}

impl TextPath {
    /// Every path, primary first.
    pub const ALL: [Self; 2] = [Self::DirectWrite, Self::Gdi];

    /// The stable name used by logs and diagnostics.
    pub fn name(self) -> &'static str {
        match self {
            Self::DirectWrite => "directwrite",
            Self::Gdi => "gdi",
        }
    }
}

impl std::fmt::Display for TextPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// The outcome of one attempt to create the primary backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attempt<T> {
    /// The primary backend was created.
    Primary(T),
    /// It could not be created; the fallback is in use.
    Fallback,
}

impl<T> Attempt<T> {
    /// The path this attempt settled on.
    pub fn path(&self) -> TextPath {
        match self {
            Self::Primary(_) => TextPath::DirectWrite,
            Self::Fallback => TextPath::Gdi,
        }
    }

    /// The primary backend, when it was created.
    pub fn primary(&self) -> Option<&T> {
        match self {
            Self::Primary(value) => Some(value),
            Self::Fallback => None,
        }
    }

    /// Consume the attempt, keeping the primary backend if there is one.
    pub fn into_primary(self) -> Option<T> {
        match self {
            Self::Primary(value) => Some(value),
            Self::Fallback => None,
        }
    }
}

/// Try to create the primary backend, reporting the fallback when it returns
/// `None`.
///
/// The closure is the whole COM creation sequence: it returns `None` on any
/// failure (each step's error already collapsed), so this function only makes
/// the some/none decision explicit and keeps it identical for every caller.
pub fn attempt<T>(primary: impl FnOnce() -> Option<T>) -> Attempt<T> {
    match primary() {
        Some(value) => Attempt::Primary(value),
        None => Attempt::Fallback,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_created_backend_is_the_primary_path() {
        let attempt = attempt(|| Some(41));
        assert_eq!(attempt.path(), TextPath::DirectWrite);
        assert_eq!(attempt.primary(), Some(&41));
        assert_eq!(attempt.into_primary(), Some(41));
    }

    #[test]
    fn an_injected_creation_failure_falls_back_to_gdi() {
        // The abstraction the real COM sequence plugs into: a creation that
        // fails at any step returns `None` and must select the GDI path, not
        // panic or leave the backend absent.
        let attempt: Attempt<u32> = attempt(|| None);
        assert_eq!(attempt.path(), TextPath::Gdi);
        assert_eq!(attempt.primary(), None);
        assert_eq!(attempt.into_primary(), None);
    }

    #[test]
    fn paths_have_stable_names() {
        assert_eq!(TextPath::DirectWrite.name(), "directwrite");
        assert_eq!(TextPath::Gdi.name(), "gdi");
        assert_eq!(TextPath::Gdi.to_string(), "gdi");
        assert_eq!(TextPath::ALL, [TextPath::DirectWrite, TextPath::Gdi]);
    }
}
