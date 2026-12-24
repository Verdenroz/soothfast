//! Which accept, if any, sets the ceiling for one metric of one bench.

use super::{DIR, Entries, LOCKFILE, Record};

/// One metric of a bench, as the reference of a comparison has it.
pub struct Ask<'a> {
    pub id: &'a str,
    pub metric: &'a str,
    pub base_fingerprint: &'a str,
    /// The reference's value; `None` when the comparison is with an older,
    /// cheaper reference on purpose.
    pub reference: Option<f64>,
    /// The metric's own threshold, in percent.
    pub limit_pct: f64,
}

/// The accept that applies to an [`Ask`].
pub struct Ceiling<'a> {
    pub value: f64,
    /// The file that holds it, from the workspace root.
    pub file: String,
    pub justification: Option<&'a str>,
}

impl Ceiling<'_> {
    /// One-sided: anything at or under the accepted value passes.
    pub fn allows(&self, new_value: f64, limit_pct: f64) -> bool {
        new_value <= self.value + self.value * limit_pct / 100.0
    }
}

/// The highest accept that applies. Records win over [`LOCKFILE`] for a
/// metric they hold, and a record another one supersedes is dead for it.
pub fn ceiling<'a>(entries: &'a Entries, records: &'a [Record], ask: &Ask) -> Option<Ceiling<'a>> {
    let holding: Vec<&Record> = records
        .iter()
        .filter(|r| r.item == ask.id && r.metrics.contains_key(ask.metric))
        .collect();
    if holding.is_empty() {
        let entry = entries.get(ask.id)?;
        if entry.base_fingerprint != ask.base_fingerprint {
            return None;
        }
        return Some(Ceiling {
            value: *entry.metrics.get(ask.metric)?,
            file: LOCKFILE.into(),
            justification: entry.justifications.last().map(|j| j.text.as_str()),
        });
    }
    let value = |r: &Record| r.metrics[ask.metric];
    holding
        .iter()
        .filter(|r| !holding.iter().any(|by| by.supersedes.contains(&r.name)))
        .filter(|r| r.base_fingerprint == ask.base_fingerprint && reviewed(r, ask))
        .max_by(|a, b| value(a).total_cmp(&value(b)))
        .map(|r| Ceiling {
            value: value(r),
            file: format!("{DIR}/{}", r.name),
            justification: r.justifications.last().map(|j| j.text.as_str()),
        })
}

/// Whether the reference still costs about what the accept was reviewed
/// against. A cheaper one would widen what the author agreed to. Walltime
/// differs between machines by more than its threshold, so it is not compared.
fn reviewed(record: &Record, ask: &Ask) -> bool {
    if ask.metric == "walltime_median_ns" {
        return true;
    }
    ask.reference
        .zip(record.reference.get(ask.metric))
        .is_none_or(|(now, then)| now >= then - then * ask.limit_pct / 100.0)
}

/// Whether anything accepted names `id`'s `metric`, applicable or not.
pub fn holds(entries: &Entries, records: &[Record], id: &str, metric: &str) -> bool {
    records
        .iter()
        .any(|r| r.item == id && r.metrics.contains_key(metric))
        || entries
            .get(id)
            .is_some_and(|e| e.metrics.contains_key(metric))
}

#[cfg(test)]
mod tests;
