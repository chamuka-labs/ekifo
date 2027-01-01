//! Turns the coordinates a caller gave into ones a query can use (ADR-003).

use crate::view::At;
use crate::world::World;

/// Coordinates as asked for. Give all three, or none for the present.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Asked {
    pub valid_at_us: Option<i64>,
    pub known_at_seq: Option<i64>,
    pub evaluated_at_us: Option<i64>,
}

/// Two journal positions compared at one pair of instants.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AskedRange {
    /// Not included. The start of the journal by default.
    pub from_seq: Option<i64>,
    /// Included. The end of the journal by default.
    pub to_seq: Option<i64>,
    pub valid_at_us: Option<i64>,
    pub evaluated_at_us: Option<i64>,
}

impl World {
    /// The caller's clock, but never before the last event, because a journal can be dated ahead of it.
    pub fn present_us(&self, clock_us: i64) -> i64 {
        clock_us.max(self.last_ingested_us())
    }

    pub fn locate(&self, asked: Asked, clock_us: i64) -> Result<At, String> {
        let now_us = self.present_us(clock_us);
        let at = match (asked.valid_at_us, asked.known_at_seq, asked.evaluated_at_us) {
            (None, None, None) => At {
                valid_at_us: now_us,
                known_at_seq: self.head(),
                evaluated_at_us: now_us,
            },
            (Some(valid_at_us), Some(known_at_seq), Some(evaluated_at_us)) => At {
                valid_at_us,
                known_at_seq,
                evaluated_at_us,
            },
            _ => {
                return Err(
                    "a historical query needs valid_at, known_at and evaluated_at together".into(),
                );
            }
        };
        self.check(at)
    }

    /// Naming a position makes the comparison historical, so it needs both instants too.
    pub fn locate_range(&self, asked: AskedRange, clock_us: i64) -> Result<(At, At), String> {
        let is_historical = asked.from_seq.is_some() || asked.to_seq.is_some();
        let now_us = self.present_us(clock_us);
        let (valid_at_us, evaluated_at_us) = match (asked.valid_at_us, asked.evaluated_at_us) {
            (Some(valid), Some(evaluated)) => (valid, evaluated),
            (None, None) if !is_historical => (now_us, now_us),
            _ => {
                return Err("a historical comparison needs valid_at and evaluated_at".into());
            }
        };
        let at = |known_at_seq| {
            self.check(At {
                valid_at_us,
                known_at_seq,
                evaluated_at_us,
            })
        };
        let from = at(asked.from_seq.unwrap_or(0))?;
        let to = at(asked.to_seq.unwrap_or(self.head()))?;
        if from.known_at_seq > to.known_at_seq {
            return Err(format!(
                "seq {} is after seq {}",
                from.known_at_seq, to.known_at_seq
            ));
        }
        Ok((from, to))
    }

    fn check(&self, at: At) -> Result<At, String> {
        if at.valid_at_us < 0 || at.known_at_seq < 0 || at.evaluated_at_us < 0 {
            return Err("coordinates cannot be negative".into());
        }
        if at.known_at_seq > self.head() {
            return Err(format!("the journal ends at seq {}", self.head()));
        }
        Ok(at)
    }
}
