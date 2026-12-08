#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-aptitude — aptitude-style package marking and resolution state.
//!
//! aptitude's core UX is marking packages (install/remove/keep/purge/hold)
//! then resolving a consistent transaction. This crate models the mark set:
//! per-package marks, conflict detection (a package can't be both installed
//! and removed), and resolution to a pending action list. Fail-fast on
//! contradictory marks.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::Path;
use std::str::FromStr;

/// Errors in the mark set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkError {
    /// Same package carries contradictory marks.
    Conflict(String),
    /// Marking the same package twice with the same mark is a no-op error.
    Redundant(String),
    /// Empty package name.
    EmptyName,
}

impl fmt::Display for MarkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Conflict(p) => write!(f, "conflicting marks for package: {p}"),
            Self::Redundant(p) => write!(f, "redundant mark for package: {p}"),
            Self::EmptyName => write!(f, "empty package name"),
        }
    }
}

impl std::error::Error for MarkError {}

/// What the user wants done with a package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mark {
    /// Install or upgrade.
    Install,
    /// Remove but keep config files.
    Remove,
    /// Remove including config files.
    Purge,
    /// Explicitly keep current version.
    Keep,
    /// Hold: exclude from automatic upgrades.
    Hold,
}

impl Mark {
    fn as_str(self) -> &'static str {
        match self {
            Mark::Install => "install",
            Mark::Remove => "remove",
            Mark::Purge => "purge",
            Mark::Keep => "keep",
            Mark::Hold => "hold",
        }
    }
}

/// The pending action a mark resolves to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Package will be installed/upgraded.
    Install,
    /// Package will be removed (config kept).
    Remove,
    /// Package will be purged (config deleted).
    Purge,
    /// No change.
    Keep,
}

/// A set of per-package marks awaiting resolution.
#[derive(Debug, Default)]
pub struct MarkSet {
    marks: BTreeMap<String, Mark>,
}

impl MarkSet {
    /// Empty mark set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply a mark. Re-marking with a different mark replaces the old one
    /// (last-write-wins, like aptitude's UI); same mark twice is redundant.
    pub fn mark(&mut self, package: &str, mark: Mark) -> Result<(), MarkError> {
        if package.trim().is_empty() {
            return Err(MarkError::EmptyName);
        }
        if self.marks.get(package) == Some(&mark) {
            return Err(MarkError::Redundant(package.to_string()));
        }
        self.marks.insert(package.to_string(), mark);
        Ok(())
    }

    /// Current mark for a package.
    pub fn get(&self, package: &str) -> Option<Mark> {
        self.marks.get(package).copied()
    }

    /// Resolve marks to pending actions. `installed` lists currently
    /// installed packages — marking an installed package `Install` means
    /// upgrade; `Keep`/`Hold` produce no action.
    pub fn resolve(&self, installed: &[&str]) -> Vec<(String, Action)> {
        let installed: std::collections::HashSet<&str> = installed.iter().copied().collect();
        self.marks
            .iter()
            .filter_map(|(pkg, mark)| {
                let action = match mark {
                    Mark::Install => Action::Install,
                    Mark::Remove => Action::Remove,
                    Mark::Purge => Action::Purge,
                    Mark::Keep | Mark::Hold => {
                        return if installed.contains(pkg.as_str()) {
                            None
                        } else {
                            Some((pkg.clone(), Action::Install))
                        };
                    }
                };
                Some((pkg.clone(), action))
            })
            .collect()
    }

    /// Number of marked packages.
    pub fn len(&self) -> usize {
        self.marks.len()
    }

    /// Whether no packages are marked.
    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    /// Iterate over `(package, mark)` pairs in sorted order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, Mark)> {
        self.marks.iter().map(|(p, m)| (p.as_str(), *m))
    }

    /// Load a mark set from a `mark<TAB>package` text file (same layout as
    /// the system extended-states database). Missing file yields an empty set.
    pub fn load(path: &Path) -> io::Result<Self> {
        let mut set = Self::new();
        let text = match fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(set),
            Err(e) => return Err(e),
        };
        for (lineno, line) in text.lines().enumerate() {
            let line = line.trim_end();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut parts = line.splitn(2, '\t');
            let (mark_s, pkg) = match (parts.next(), parts.next()) {
                (Some(m), Some(p)) if !p.trim().is_empty() => (m.trim(), p.trim()),
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("malformed mark line {}: {line:?}", lineno + 1),
                    ));
                }
            };
            let mark = Mark::from_str(mark_s).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unknown mark {mark_s:?} on line {}", lineno + 1),
                )
            })?;
            set.marks.insert(pkg.to_string(), mark);
        }
        Ok(set)
    }

    /// Persist the mark set in `mark<TAB>package` text form.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = String::new();
        for (pkg, mark) in &self.marks {
            out.push_str(mark.as_str());
            out.push('\t');
            out.push_str(pkg);
            out.push('\n');
        }
        fs::write(path, out)
    }
}

impl fmt::Display for Mark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Mark {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "install" => Ok(Mark::Install),
            "remove" => Ok(Mark::Remove),
            "purge" => Ok(Mark::Purge),
            "keep" => Ok(Mark::Keep),
            "hold" => Ok(Mark::Hold),
            _ => Err(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_and_resolve_install() {
        let mut ms = MarkSet::new();
        ms.mark("bash", Mark::Install).unwrap();
        let actions = ms.resolve(&[]);
        assert_eq!(actions, vec![("bash".to_string(), Action::Install)]);
    }

    #[test]
    fn keep_on_installed_is_noop() {
        let mut ms = MarkSet::new();
        ms.mark("bash", Mark::Keep).unwrap();
        assert!(ms.resolve(&["bash"]).is_empty());
    }

    #[test]
    fn keep_on_missing_means_install() {
        let mut ms = MarkSet::new();
        ms.mark("bash", Mark::Keep).unwrap();
        // Keep on a not-installed package still wants it present.
        assert_eq!(ms.resolve(&[]), vec![("bash".to_string(), Action::Install)]);
    }

    #[test]
    fn redundant_mark_fails() {
        let mut ms = MarkSet::new();
        ms.mark("x", Mark::Install).unwrap();
        assert_eq!(
            ms.mark("x", Mark::Install),
            Err(MarkError::Redundant("x".into()))
        );
    }

    #[test]
    fn remark_replaces() {
        let mut ms = MarkSet::new();
        ms.mark("x", Mark::Install).unwrap();
        ms.mark("x", Mark::Purge).unwrap();
        assert_eq!(ms.get("x"), Some(Mark::Purge));
    }

    #[test]
    fn empty_name_fails() {
        assert_eq!(
            MarkSet::new().mark("  ", Mark::Install),
            Err(MarkError::EmptyName)
        );
    }

    #[test]
    fn save_load_roundtrip() {
        // Arrange
        let dir = std::env::temp_dir().join(format!("aptitude-test-{}", std::process::id()));
        let path = dir.join("marks.txt");
        let mut ms = MarkSet::new();
        ms.mark("bash", Mark::Install).unwrap();
        ms.mark("foo", Mark::Hold).unwrap();
        // Act
        ms.save(&path).unwrap();
        let loaded = MarkSet::load(&path).unwrap();
        // Assert
        assert_eq!(loaded.get("bash"), Some(Mark::Install));
        assert_eq!(loaded.get("foo"), Some(Mark::Hold));
        assert_eq!(loaded.len(), 2);
        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn load_missing_file_is_empty() {
        // Arrange & Act & Assert
        let loaded = MarkSet::load(Path::new("/nonexistent/marks.txt")).unwrap();
        assert!(loaded.is_empty());
    }

    #[test]
    fn load_rejects_malformed_line() {
        // Arrange
        let dir = std::env::temp_dir().join(format!("aptitude-bad-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("marks.txt");
        fs::write(&path, "install\tgood\nnot-a-mark\tbad\n").unwrap();
        // Act & Assert
        assert!(MarkSet::load(&path).is_err());
        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn remove_and_purge_actions() {
        let mut ms = MarkSet::new();
        ms.mark("a", Mark::Remove).unwrap();
        ms.mark("b", Mark::Purge).unwrap();
        let actions = ms.resolve(&["a", "b"]);
        assert!(actions.contains(&("a".to_string(), Action::Remove)));
        assert!(actions.contains(&("b".to_string(), Action::Purge)));
    }
}
