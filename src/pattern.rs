//! aptitude search-pattern language (`aptitude search 'PATTERN'`).
//!
//! Supported subset of the real aptitude pattern syntax:
//!
//! - `~n <pat>` / `~n<pat>`  — package name substring (real `~n` is a
//!   regex; substring is the dependency-free approximation)
//! - `~g <glob>`            — package name glob (`*`, `?`)
//! - `~i`                     — installed packages
//! - `~M`                     — manually installed (not auto)
//! - `~U`                     — upgradable (installed, newer candidate)
//! - `~v <glob>`              — version glob
//! - `~P <glob>`              — priority glob (e.g. `required`, `optional`)
//! - `~s <glob>`              — archive section glob
//! - `~A <arch>`              — architecture match
//! - `~d <glob>`              — description glob
//! - bare word                — name substring match
//! - `!` `&` `|` `(` `)`      — NOT / AND / OR / grouping
//!
//! Adjacent patterns without an explicit operator are AND-ed; `!` binds
//! tightest, then `&`, then `|`. Real aptitude additionally has `~r`
//! (regex), `~W` (task), `~O` (origin), `~t` (section glob) and virtual
//! `~`-prefixed pseudo-patterns — those are intentionally out of scope.

use std::fmt;

/// Attributes a package must expose for pattern evaluation.
#[derive(Debug, Clone, Default)]
pub struct PkgAttrs {
    /// Binary package name.
    pub name: String,
    /// Installed/candidate version string.
    pub version: String,
    /// Whether the package is installed.
    pub installed: bool,
    /// Whether it was manually requested (vs auto-installed dep).
    pub manual: bool,
    /// Whether a newer candidate exists.
    pub upgradable: bool,
    /// Archive priority (`required`, `important`, `standard`, ...).
    pub priority: String,
    /// Archive section (`utils`, `net`, ...).
    pub section: String,
    /// Architecture (`amd64`, `all`, ...).
    pub arch: String,
    /// Short+long description.
    pub description: String,
}

/// Parse error with the offending token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatternError(pub String);

impl fmt::Display for PatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid aptitude pattern: {}", self.0)
    }
}
impl std::error::Error for PatternError {}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Term {
    NameGlob(String),
    Installed,
    Manual,
    Upgradable,
    VersionGlob(String),
    PriorityGlob(String),
    SectionGlob(String),
    Arch(String),
    DescGlob(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    Term(Term),
    Not(Box<Node>),
    And(Box<Node>, Box<Node>),
    Or(Box<Node>, Box<Node>),
}

/// A parsed aptitude search pattern.
#[derive(Debug, Clone)]
pub struct Pattern {
    root: Node,
}

impl Pattern {
    /// Parse a pattern expression.
    pub fn parse(input: &str) -> Result<Self, PatternError> {
        let toks = tokenize(input)?;
        let mut p = Parser { toks, pos: 0 };
        let root = p.parse_or()?;
        if p.pos != p.toks.len() {
            return Err(PatternError(format!("unexpected '{}'", p.toks[p.pos])));
        }
        Ok(Self { root })
    }

    /// Whether the pattern matches the given package attributes.
    pub fn matches(&self, pkg: &PkgAttrs) -> bool {
        eval(&self.root, pkg)
    }

    /// Filter an iterator of package attributes.
    pub fn filter<'a, I>(&self, pkgs: I) -> Vec<PkgAttrs>
    where
        I: IntoIterator<Item = &'a PkgAttrs>,
    {
        pkgs.into_iter()
            .filter(|p| self.matches(p))
            .cloned()
            .collect()
    }
}

// ---------- tokenizer ----------

fn tokenize(input: &str) -> Result<Vec<String>, PatternError> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = input.chars().peekable();
    let flush = |cur: &mut String, out: &mut Vec<String>| {
        if !cur.is_empty() {
            out.push(std::mem::take(cur));
        }
    };
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => flush(&mut cur, &mut out),
            '(' | ')' | '!' | '&' | '|' => {
                flush(&mut cur, &mut out);
                out.push(c.to_string());
            }
            '~' if cur.is_empty() => {
                // '~' at token start: '~' + one flag letter + optional
                // attached arg (everything up to whitespace/operator).
                let mut t = String::from("~");
                if let Some(&n) = chars.peek() {
                    if n.is_ascii_alphabetic() {
                        t.push(n);
                        chars.next();
                        while let Some(&m) = chars.peek() {
                            if m.is_whitespace() || matches!(m, '(' | ')' | '&' | '|' | '!') {
                                break;
                            }
                            t.push(m);
                            chars.next();
                        }
                    }
                }
                out.push(t);
            }
            _ => cur.push(c),
        }
    }
    flush(&mut cur, &mut out);
    Ok(out)
}

// ---------- parser (precedence: ! > & > |; adjacency = AND) ----------

struct Parser {
    toks: Vec<String>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&str> {
        self.toks.get(self.pos).map(String::as_str)
    }

    fn next(&mut self) -> Option<String> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn parse_or(&mut self) -> Result<Node, PatternError> {
        let mut lhs = self.parse_and()?;
        while self.peek() == Some("|") {
            self.next();
            let rhs = self.parse_and()?;
            lhs = Node::Or(Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<Node, PatternError> {
        let mut lhs = self.parse_unary()?;
        loop {
            match self.peek() {
                Some("&") => {
                    self.next();
                    let rhs = self.parse_unary()?;
                    lhs = Node::And(Box::new(lhs), Box::new(rhs));
                }
                // Adjacency = AND: next token starts a new unary.
                Some(t) if starts_unary(t) => {
                    let rhs = self.parse_unary()?;
                    lhs = Node::And(Box::new(lhs), Box::new(rhs));
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Node, PatternError> {
        match self.peek() {
            Some("!") => {
                self.next();
                Ok(Node::Not(Box::new(self.parse_unary()?)))
            }
            Some("(") => {
                self.next();
                let n = self.parse_or()?;
                if self.next().as_deref() != Some(")") {
                    return Err(PatternError("missing ')'".into()));
                }
                Ok(n)
            }
            Some(_) => self.parse_term().map(Node::Term),
            None => Err(PatternError("unexpected end of pattern".into())),
        }
    }

    fn parse_term(&mut self) -> Result<Term, PatternError> {
        let tok = self
            .next()
            .ok_or_else(|| PatternError("empty pattern".into()))?;
        if let Some(code) = tok.strip_prefix('~') {
            let (flag, attached) = split_flag(code);
            // Only argument-taking flags consume a following token;
            // '~i foo' must leave 'foo' for the AND-adjacency rule.
            let needs_arg = matches!(flag, "n" | "g" | "v" | "P" | "s" | "t" | "A" | "d");
            let arg = if !attached.is_empty() {
                Some(attached.to_string())
            } else if needs_arg {
                // The argument must be a real token, not an operator.
                match self.peek() {
                    Some(t) if is_operator(t) => None,
                    _ => self.next(),
                }
            } else {
                None
            };
            return term_for_flag(flag, arg, &tok);
        }
        // Bare word → name substring match.
        Ok(Term::NameGlob(format!("*{}*", tok)))
    }
}

/// Split "nfoo" into ("n", "foo"); "i" into ("i", "").
fn split_flag(code: &str) -> (&str, &str) {
    // Single-letter flags consume the rest as the argument when present.
    let mut it = code.char_indices();
    match it.next() {
        Some((_, c)) if c.is_ascii_alphabetic() => {
            let flag_end = it.next().map(|(i, _)| i).unwrap_or(code.len());
            (&code[..flag_end], &code[flag_end..])
        }
        _ => (code, ""),
    }
}

fn is_operator(t: &str) -> bool {
    matches!(t, "(" | ")" | "!" | "&" | "|")
}

fn starts_unary(t: &str) -> bool {
    t == "(" || t == "!" || t.starts_with('~') || !is_operator(t)
}

fn term_for_flag(flag: &str, arg: Option<String>, orig: &str) -> Result<Term, PatternError> {
    match flag {
        // Flags taking no argument.
        "i" | "M" | "U" => {
            if arg.is_some() {
                return Err(PatternError(format!("{orig} takes no argument")));
            }
            Ok(match flag {
                "i" => Term::Installed,
                "M" => Term::Manual,
                _ => Term::Upgradable,
            })
        }
        // Flags requiring an argument.
        "n" | "g" | "v" | "P" | "s" | "t" | "A" | "d" => match arg {
            Some(a) if !a.is_empty() => Ok(match flag {
                // Real '~n' is a regex — substring match is the closest
                // dependency-free approximation; '~g' is the glob form.
                "n" => Term::NameGlob(format!("*{a}*")),
                "g" => Term::NameGlob(a),
                "v" => Term::VersionGlob(a),
                "P" => Term::PriorityGlob(a),
                "s" | "t" => Term::SectionGlob(a),
                "A" => Term::Arch(a),
                _ => Term::DescGlob(a),
            }),
            _ => Err(PatternError(format!("{orig} needs an argument"))),
        },
        _ => Err(PatternError(format!("unknown pattern flag '~{flag}'"))),
    }
}

// ---------- evaluation ----------

fn eval(n: &Node, pkg: &PkgAttrs) -> bool {
    match n {
        Node::Term(t) => term_matches(t, pkg),
        Node::Not(x) => !eval(x, pkg),
        Node::And(a, b) => eval(a, pkg) && eval(b, pkg),
        Node::Or(a, b) => eval(a, pkg) || eval(b, pkg),
    }
}

fn term_matches(t: &Term, p: &PkgAttrs) -> bool {
    match t {
        Term::NameGlob(g) => glob_match(g, &p.name, true),
        Term::Installed => p.installed,
        Term::Manual => p.manual,
        Term::Upgradable => p.upgradable,
        Term::VersionGlob(g) => glob_match(g, &p.version, false),
        Term::PriorityGlob(g) => glob_match(g, &p.priority, true),
        Term::SectionGlob(g) => glob_match(g, &p.section, true),
        Term::Arch(a) => p.arch == *a || p.arch == "all",
        Term::DescGlob(g) => glob_match(g, &p.description, true),
    }
}

/// Glob match: `*` any run, `?` single char, case-insensitive when asked.
pub fn glob_match(pat: &str, text: &str, ci: bool) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = if ci {
        (
            pat.to_lowercase().chars().collect(),
            text.to_lowercase().chars().collect(),
        )
    } else {
        (pat.chars().collect(), text.chars().collect())
    };
    // Classic wildcard DP.
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (usize::MAX, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = pi;
            mark = ti;
            pi += 1;
        } else if star != usize::MAX {
            pi = star + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(name: &str) -> PkgAttrs {
        PkgAttrs {
            name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn arrange_terms_act_match_assert_flags() {
        let p = Pattern::parse("~i & ~npython").unwrap();
        let mut inst = pkg("python3");
        inst.installed = true;
        assert!(p.matches(&inst));
        assert!(!p.matches(&pkg("python3"))); // not installed
        assert!(!p.matches(&pkg("bash"))); // wrong name

        let m = Pattern::parse("~M | ~U").unwrap();
        let mut man = pkg("vim");
        man.manual = true;
        assert!(m.matches(&man));
        let mut up = pkg("curl");
        up.upgradable = true;
        assert!(m.matches(&up));
        assert!(!m.matches(&pkg("curl")));
    }

    #[test]
    fn arrange_globs_act_match_assert_wildcards() {
        assert!(Pattern::parse("~nlib*").unwrap().matches(&pkg("libc6")));
        assert!(Pattern::parse("~ngnome-?hell")
            .unwrap()
            .matches(&pkg("gnome-shell")));
        assert!(!Pattern::parse("~ngnome-?hell")
            .unwrap()
            .matches(&pkg("gnome-hell")));
        // Bare word = name substring.
        assert!(Pattern::parse("shell")
            .unwrap()
            .matches(&pkg("gnome-shell")));
    }

    #[test]
    fn arrange_logic_act_match_assert_precedence() {
        // ! binds tightest: ~i & !~nfoo
        let p = Pattern::parse("~i & !~nfoo").unwrap();
        let mut bash = pkg("bash");
        bash.installed = true;
        assert!(p.matches(&bash));
        let mut foo = pkg("foo");
        foo.installed = true;
        assert!(!p.matches(&foo));

        // | lowest: ~nfoo | ~nbar & ~i  ==  ~nfoo | (~nbar & ~i)
        let p2 = Pattern::parse("~nfoo | ~nbar & ~i").unwrap();
        let mut bar = pkg("bar");
        bar.installed = true;
        assert!(p2.matches(&bar));
        assert!(p2.matches(&pkg("foo"))); // foo matches even uninstalled
        let mut baz = pkg("baz");
        baz.installed = true;
        assert!(!p2.matches(&baz));
    }

    #[test]
    fn arrange_parens_act_match_assert_grouping() {
        let p = Pattern::parse("(~nfoo | ~nbar) & ~i").unwrap();
        let mut foo = pkg("foo");
        foo.installed = true;
        assert!(p.matches(&foo));
        assert!(!p.matches(&pkg("foo"))); // not installed
    }

    #[test]
    fn arrange_attrs_act_match_assert_fields() {
        let mut p = pkg("hello");
        p.version = "2.12.1-1".into();
        p.priority = "optional".into();
        p.section = "devel".into();
        p.arch = "amd64".into();
        p.description = "example package".into();
        assert!(Pattern::parse("~v2*").unwrap().matches(&p));
        assert!(Pattern::parse("~Popt*").unwrap().matches(&p));
        assert!(Pattern::parse("~sdev*").unwrap().matches(&p));
        assert!(Pattern::parse("~Aamd64").unwrap().matches(&p));
        assert!(!Pattern::parse("~Aarm64").unwrap().matches(&p));
        // arch 'all' packages match any ~A query
        let mut q = pkg("x");
        q.arch = "all".into();
        assert!(Pattern::parse("~Aarm64").unwrap().matches(&q));
    }

    #[test]
    fn arrange_bad_act_parse_assert_errors() {
        assert!(Pattern::parse("~i &").is_err());
        assert!(Pattern::parse("~zfoo").is_err());
        assert!(Pattern::parse("(~i").is_err());
        assert!(Pattern::parse("").is_err());
        assert!(Pattern::parse("~n").is_err()); // missing arg
        assert!(Pattern::parse("~n & ~i").is_err()); // operator is not an arg
        assert!(Pattern::parse("~ifoo").is_err()); // no-arg flag with suffix
        assert!(Pattern::parse("~zfoo").is_err());
    }
}
