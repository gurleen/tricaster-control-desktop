//! Audio meters from `/v1/vu_notifications`.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use futures_util::StreamExt as _;
use tokio_tungstenite::tungstenite::Message;

use super::{
    Channel, Endpoint,
    connection::{Backoff, TaskGuard, Throttle, spawn},
    mixer::MeterRows,
};

/// Bottom of the meter scale, dB. Anything quieter reads as this.
pub const VU_FLOOR: f32 = -60.;
/// Top of the meter scale, dB (LivePanel's dBVU scale runs -60 to +20).
pub const VU_CEIL: f32 = 20.;

const PEAK_HOLD: Duration = Duration::from_millis(1200);
const PEAK_FALL_DB_PER_S: f32 = 24.;
/// Level slots per record, of which only the first two (L/R) are used.
const SLOTS: usize = 16;
const RECORD: usize = 2 + SLOTS * 4 + 1;
/// Meters redraw at most this often.
const REDRAW: Duration = Duration::from_millis(33);

/// One row of a meter message.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Record {
    pub output: bool,
    pub row: u8,
    pub db: [f32; 2],
    pub muted: bool,
}

/// Layout, as LivePanel decodes it: u8 channel count, u8 row (bit 7 set for
/// output rows), 16 little-endian f32 level ratios, u8 muted.
pub fn parse(data: &[u8]) -> Vec<Record> {
    let (records, _) = data.as_chunks::<RECORD>();
    records
        .iter()
        .map(|r| {
            let db = |slot: usize| {
                let at = 2 + slot * 4;
                let ratio = f32::from_le_bytes([r[at], r[at + 1], r[at + 2], r[at + 3]]);
                if ratio > 0. {
                    (20. * ratio.log10()).max(VU_FLOOR)
                } else {
                    VU_FLOOR
                }
            };
            Record {
                output: r[1] & 0x80 != 0,
                row: r[1] & 0x7f,
                db: [db(0), db(1)],
                muted: r[RECORD - 1] == 1,
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug)]
pub struct Level {
    /// Left and right, dB.
    pub db: [f32; 2],
    /// Held peaks, dB.
    pub peak: [f32; 2],
    pub muted: bool,
    peak_at: [Instant; 2],
    at: Instant,
}

/// Current level of every channel.
#[derive(Default)]
pub struct Meters(HashMap<Channel, Level>);

impl Meters {
    pub fn get(&self, ch: &Channel) -> Option<&Level> {
        self.0.get(ch)
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn apply(&mut self, records: &[Record], rows: &MeterRows, now: Instant) {
        for r in records {
            let list = if r.output { &rows.outputs } else { &rows.inputs };
            let Some(Some(ch)) = list.get(r.row as usize) else {
                continue;
            };
            let next = match self.0.get(ch) {
                None => Level {
                    db: r.db,
                    peak: r.db,
                    muted: r.muted,
                    peak_at: [now; 2],
                    at: now,
                },
                Some(prev) => prev.advance(r, now),
            };
            self.0.insert(ch.clone(), next);
        }
    }
}

impl Level {
    fn advance(&self, r: &Record, now: Instant) -> Self {
        let mut next = Self {
            db: r.db,
            muted: r.muted,
            at: now,
            ..*self
        };
        let fall = PEAK_FALL_DB_PER_S * now.saturating_duration_since(self.at).as_secs_f32();
        for i in 0..2 {
            if r.db[i] >= self.peak[i] {
                (next.peak[i], next.peak_at[i]) = (r.db[i], now);
            } else if now.saturating_duration_since(self.peak_at[i]) >= PEAK_HOLD {
                next.peak[i] = (self.peak[i] - fall).max(r.db[i]);
            }
        }
        next
    }
}

/// Streams meter records until the guard is dropped.
pub fn watch(endpoint: Endpoint) -> (TaskGuard, async_channel::Receiver<Vec<Record>>) {
    let (tx, rx) = async_channel::bounded(1);
    let task = spawn(async move {
        let mut backoff = Backoff::default();
        loop {
            if let Ok(mut ws) = endpoint.socket("/v1/vu_notifications", &[]).await {
                backoff.reset();
                let mut throttle = Throttle::new(REDRAW);
                // Newest record per row since the last update.
                let mut latest: HashMap<(bool, u8), Record> = HashMap::new();
                loop {
                    tokio::select! {
                        message = ws.next() => match message {
                            Some(Ok(Message::Binary(data))) => {
                                latest.extend(parse(&data).into_iter().map(|r| ((r.output, r.row), r)));
                            }
                            Some(Ok(_)) => {}
                            _ => break,
                        },
                        () = tokio::time::sleep_until(throttle.ready_at()), if !latest.is_empty() => {
                            throttle.mark();
                            if tx.send(latest.drain().map(|(_, r)| r).collect()).await.is_err() {
                                return;
                            }
                        }
                    }
                }
            }
            backoff.wait().await;
        }
    });
    (task, rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(row: u8, l: f32, r: f32, muted: bool) -> Vec<u8> {
        let mut v = vec![2, row];
        for i in 0..SLOTS {
            v.extend([l, r].get(i).copied().unwrap_or(0.).to_le_bytes());
        }
        v.push(muted as u8);
        v
    }

    #[test]
    fn parses_rows_and_ignores_a_cut_off_tail() {
        let mut data = record(3, 1., 0., false);
        data.extend(record(0x80 | 1, 10., 0.1, true));
        data.extend([2, 4, 0]);
        let got = parse(&data);
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].output, got[0].row, got[0].db), (false, 3, [0., VU_FLOOR]));
        assert_eq!((got[1].output, got[1].row, got[1].muted), (true, 1, true));
        assert!((got[1].db[0] - 20.).abs() < 1e-4 && (got[1].db[1] + 20.).abs() < 1e-4);
    }

    #[test]
    fn peaks_hold_then_fall() {
        let rows = MeterRows {
            inputs: vec![Some(Channel::new("input1"))],
            outputs: vec![],
        };
        let rec = |db| {
            [Record {
                output: false,
                row: 0,
                db: [db; 2],
                muted: false,
            }]
        };
        let (mut m, t0) = (Meters::default(), Instant::now());
        let ms = Duration::from_millis;
        let peak = |m: &Meters| m.get(&Channel::new("input1")).unwrap().peak[0];
        m.apply(&rec(0.), &rows, t0);
        m.apply(&rec(-40.), &rows, t0 + ms(1000));
        assert_eq!(peak(&m), 0.);
        m.apply(&rec(-40.), &rows, t0 + ms(1500));
        assert!((peak(&m) + 12.).abs() < 1e-3);
        m.apply(&rec(-5.), &rows, t0 + ms(1600));
        assert_eq!(peak(&m), -5.);
    }
}
