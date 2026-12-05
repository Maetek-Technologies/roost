use chrono::{DateTime, Duration, Utc};

/// How a review went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Still useful — push the next review further out.
    Useful,
    /// Useful but shaky — shorter interval.
    Hard,
    /// Not now — check again tomorrow.
    Snooze,
    /// Dead. The caller should archive the item.
    Dead,
}

impl Outcome {
    pub fn parse(s: &str) -> Option<Outcome> {
        match s.to_lowercase().as_str() {
            "useful" | "u" | "good" => Some(Outcome::Useful),
            "hard" | "h" => Some(Outcome::Hard),
            "snooze" | "s" => Some(Outcome::Snooze),
            "dead" | "d" | "drop" => Some(Outcome::Dead),
            _ => None,
        }
    }
}

/// New SRS state after a review. SM-2, tuned for knowledge rather than vocab.
#[derive(Debug, Clone)]
pub struct Schedule {
    pub ease: f64,
    pub interval_days: f64,
    pub repetitions: i64,
    pub due_at: DateTime<Utc>,
}

pub fn next_state(
    ease: f64,
    interval_days: f64,
    repetitions: i64,
    outcome: Outcome,
) -> Schedule {
    next_state_at(Utc::now(), ease, interval_days, repetitions, outcome)
}

/// [`next_state`] with an explicit clock, for testing.
pub fn next_state_at(
    now: DateTime<Utc>,
    ease: f64,
    interval_days: f64,
    repetitions: i64,
    outcome: Outcome,
) -> Schedule {
    match outcome {
        Outcome::Snooze => Schedule {
            ease,
            interval_days,
            repetitions,
            due_at: now + Duration::days(1),
        },
        Outcome::Dead => Schedule {
            // The caller archives dead items; this just parks them out of the way.
            ease,
            interval_days: 0.0,
            repetitions: 0,
            due_at: now + Duration::days(36_500),
        },
        Outcome::Hard | Outcome::Useful => {
            // SM-2 quality score: 5 = crisp recall, 3 = hesitant but correct.
            let q = if outcome == Outcome::Useful { 5.0 } else { 3.0 };
            let reps = repetitions + 1;
            // Classic SM-2 growth.
            let useful_interval = match reps {
                1 => 1.0,
                2 => 6.0,
                _ => (interval_days * ease).max(1.0),
            };
            let interval = if outcome == Outcome::Useful {
                useful_interval
            } else {
                // Shaky: halve the current interval (never below a day, never
                // above what "useful" would give) so the item comes back sooner.
                (interval_days * 0.5).max(1.0).min(useful_interval)
            };
            let ease = (ease + 0.1 - (5.0 - q) * (0.08 + (5.0 - q) * 0.02)).max(1.3);
            Schedule {
                ease,
                interval_days: interval,
                repetitions: reps,
                due_at: now + Duration::days(interval.round() as i64),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn useful_follows_sm2_progression() {
        let a = next_state_at(now(), 2.5, 0.0, 0, Outcome::Useful);
        assert_eq!((a.interval_days, a.repetitions), (1.0, 1));
        let b = next_state_at(now(), a.ease, a.interval_days, a.repetitions, Outcome::Useful);
        assert_eq!((b.interval_days, b.repetitions), (6.0, 2));
        let c = next_state_at(now(), b.ease, b.interval_days, b.repetitions, Outcome::Useful);
        assert!((c.interval_days - 6.0 * b.ease).abs() < 1e-9);
        assert_eq!(c.due_at, now() + Duration::days(c.interval_days.round() as i64));
    }

    #[test]
    fn useful_raises_ease() {
        let s = next_state_at(now(), 2.5, 6.0, 2, Outcome::Useful);
        assert!((s.ease - 2.6).abs() < 1e-9);
    }

    #[test]
    fn hard_shortens_interval_and_drops_ease() {
        let s = next_state_at(now(), 2.5, 20.0, 4, Outcome::Hard);
        assert_eq!(s.interval_days, 10.0);
        assert!((s.ease - 2.36).abs() < 1e-9);
        assert_eq!(s.due_at, now() + Duration::days(10));
    }

    #[test]
    fn hard_is_never_longer_than_useful() {
        for reps in 0..6 {
            let h = next_state_at(now(), 2.5, 6.0, reps, Outcome::Hard);
            let u = next_state_at(now(), 2.5, 6.0, reps, Outcome::Useful);
            assert!(h.interval_days <= u.interval_days, "reps={reps}");
        }
    }

    #[test]
    fn hard_floors_at_one_day_and_ease_at_1_3() {
        let s = next_state_at(now(), 1.3, 1.0, 1, Outcome::Hard);
        assert_eq!(s.interval_days, 1.0);
        assert_eq!(s.ease, 1.3);
    }

    #[test]
    fn snooze_keeps_state_and_returns_tomorrow() {
        let s = next_state_at(now(), 2.2, 15.0, 3, Outcome::Snooze);
        assert_eq!((s.ease, s.interval_days, s.repetitions), (2.2, 15.0, 3));
        assert_eq!(s.due_at, now() + Duration::days(1));
    }

    #[test]
    fn parse_accepts_aliases() {
        assert_eq!(Outcome::parse("U"), Some(Outcome::Useful));
        assert_eq!(Outcome::parse("drop"), Some(Outcome::Dead));
        assert_eq!(Outcome::parse("nope"), None);
    }
}
