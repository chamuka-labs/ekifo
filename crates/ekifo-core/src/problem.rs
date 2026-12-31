use std::fmt;

/// Why an event or record was refused. `code` is stable and matches the v0 fixtures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub code: &'static str,
    pub message: String,
}

impl Problem {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

/// One or more problems found together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection(pub Vec<Problem>);

impl Rejection {
    pub fn one(code: &'static str, message: impl Into<String>) -> Self {
        Self(vec![Problem::new(code, message)])
    }

    /// `Ok` when nothing was found.
    pub fn check(problems: Vec<Problem>) -> Result<(), Self> {
        if problems.is_empty() {
            Ok(())
        } else {
            Err(Self(problems))
        }
    }
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lines: Vec<_> = self.0.iter().map(Problem::to_string).collect();
        f.write_str(&lines.join("; "))
    }
}

impl std::error::Error for Rejection {}
