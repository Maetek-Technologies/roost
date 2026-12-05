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
    let now = Utc::now();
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
            let q = if outcome == Outcome::Useful { 5 } else { 3 };
            let reps = repetitions + 1;
            let interval = match reps {
                1 => 1.0,
                2 => 6.0,
                _ => (interval_days * ease).max(1.0),
            };
            let ease = (ease
                + 0.1
                - (5.0 - q as f64) * (0.08 + (5.0 - q as f64) * 0.02))
                .max(1.3);
            Schedule {
                ease,
                interval_days: interval,
                repetitions: reps,
                due_at: now + Duration::days(interval.round() as i64),
            }
        }
    }
}