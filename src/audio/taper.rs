//! Piecewise fader taper: more travel around 0 dB, like a real console.

/// Fader position (0..=1) to level, dB.
const TAPER: [(f64, f64); 5] = [(0., -100.), (0.1, -60.), (0.4, -20.), (0.75, 0.), (1., 12.)];

/// Bottom of the fader; the TriCaster treats this as -∞.
pub const FLOOR_DB: f64 = -100.;
pub const CEIL_DB: f64 = 12.;

/// Level for a fader position, to 0.1 dB.
pub fn pos_to_db(pos: f64) -> f64 {
    let pos = pos.clamp(0., 1.);
    for pair in TAPER.windows(2) {
        let ((p0, d0), (p1, d1)) = (pair[0], pair[1]);
        if pos <= p1 {
            let db = ((d0 + (pos - p0) / (p1 - p0) * (d1 - d0)) * 10.).round() / 10.;
            // Turns -0 into 0.
            return db + 0.;
        }
    }
    CEIL_DB
}

pub fn db_to_pos(db: f64) -> f64 {
    let db = clamp_db(db);
    for pair in TAPER.windows(2) {
        let ((p0, d0), (p1, d1)) = (pair[0], pair[1]);
        if db <= d1 {
            return p0 + (db - d0) / (d1 - d0) * (p1 - p0);
        }
    }
    1.
}

pub fn clamp_db(db: f64) -> f64 {
    db.clamp(FLOOR_DB, CEIL_DB)
}

/// Within half a dB of the bottom of the fader.
pub fn is_silent(db: f64) -> bool {
    db <= FLOOR_DB + 0.5
}

pub fn fmt_db(db: f64) -> String {
    if db <= -99. {
        "-∞".into()
    } else if db > 0. {
        format!("+{db:.1}")
    } else {
        format!("{db:.1}")
    }
}

/// Reads a typed level. "-inf", "-∞" and anything below the fader's range mean -∞.
pub fn parse_db(text: &str) -> Option<f64> {
    let t = text.trim().to_lowercase();
    if t.contains("inf") || t.contains('∞') {
        return Some(FLOOR_DB);
    }
    t.parse::<f64>().ok().filter(|n| n.is_finite()).map(clamp_db)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_the_taper_points() {
        for (pos, db) in TAPER {
            assert_eq!(pos_to_db(pos), db);
            assert!((db_to_pos(db) - pos).abs() < 1e-9);
        }
    }

    #[test]
    fn round_trips_to_a_tenth() {
        for tenths in -1000..=120 {
            let db = tenths as f64 / 10.;
            assert_eq!(pos_to_db(db_to_pos(db)), db);
        }
    }

    #[test]
    fn parses_typed_levels() {
        assert_eq!(parse_db(" -6.5 "), Some(-6.5));
        assert_eq!(parse_db("-inf"), Some(FLOOR_DB));
        assert_eq!(parse_db("-∞"), Some(FLOOR_DB));
        assert_eq!(parse_db("40"), Some(CEIL_DB));
        assert_eq!(parse_db("loud"), None);
        assert_eq!(parse_db("nan"), None);
    }

    #[test]
    fn zero_has_no_sign() {
        assert_eq!(fmt_db(pos_to_db(0.7499)), "0.0");
    }

    #[test]
    fn formats() {
        assert_eq!(fmt_db(-100.), "-∞");
        assert_eq!(fmt_db(3.), "+3.0");
        assert_eq!(fmt_db(0.), "0.0");
    }
}
