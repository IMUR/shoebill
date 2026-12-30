//! The decision: given a score, is this bird kept?
//!
//! One rule, in order:
//!   1. below the confidence cutoff        -> not a detection at all
//!   2. the slice (or a neighbour) had a human voice in it -> dropped
//!   3. the bird is ignored                -> rejected, "ignored"
//!   4. a location list exists, the bird is not on it, and you have not
//!      added it yourself                  -> rejected, "not_local"
//!   5. otherwise                          -> kept
//!
//! Favorites (stars) never affect what is kept. They filter the view and
//! drive notifications.

use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Keep,
    Below,
    Ignored,
    NotLocal,
}

impl Verdict {
    pub fn reason(self) -> &'static str {
        match self {
            Verdict::Keep => "kept",
            Verdict::Below => "below",
            Verdict::Ignored => "ignored",
            Verdict::NotLocal => "not_local",
        }
    }
}

pub struct Ctx<'a> {
    pub cutoff: f32,
    /// Birds the location model expects here. Empty means "no location filter".
    pub local: &'a HashSet<String>,
    pub ignored: &'a HashSet<String>,
    pub added: &'a HashSet<String>,
}

pub fn decide(sci: &str, confidence: f32, ctx: &Ctx) -> Verdict {
    if confidence < ctx.cutoff {
        return Verdict::Below;
    }
    if ctx.ignored.contains(sci) {
        return Verdict::Ignored;
    }
    if !ctx.local.is_empty() && !ctx.local.contains(sci) && !ctx.added.contains(sci) {
        return Verdict::NotLocal;
    }
    Verdict::Keep
}

/// BirdNET-Pi's privacy rule: a slice is dropped when it, or the slice right
/// before or after it, had a human voice near the top of its scores.
pub fn human_mask(human: &[bool]) -> Vec<bool> {
    (0..human.len())
        .map(|i| human[i] || (i > 0 && human[i - 1]) || (i + 1 < human.len() && human[i + 1]))
        .collect()
}

/// Rescale a stored confidence as if it had been scored with another sensitivity.
/// The model's raw output is recovered from the old slope, then squashed with the new one.
#[allow(dead_code)]
pub fn rescore(confidence: f32, old_sensitivity: f32, new_sensitivity: f32) -> f32 {
    let p = confidence.clamp(1e-6, 1.0 - 1e-6);
    let logit = (p / (1.0 - p)).ln() / slope(old_sensitivity);
    1.0 / (1.0 + (-slope(new_sensitivity) * logit).exp())
}

pub fn slope(sensitivity: f32) -> f32 {
    (1.0 - (sensitivity - 1.0)).clamp(0.5, 1.5)
}

// ---- cross-source merge (SB-23, SB-24) --------------------------------------

/// One bird saved by one microphone, kept just long enough to recognise the
/// same bird heard by its neighbours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saving {
    /// The row `insert_detection` returned. The first source to be saved owns
    /// it: its row, its clip and its notification.
    pub detection: i64,
    pub sci: String,
    /// When the chunk began, in milliseconds since the epoch.
    pub at_ms: i64,
    pub source: i64,
}

/// What was recently saved, per species, so a second microphone's hit for the
/// same bird becomes an extra hearer instead of a second row.
#[derive(Debug)]
pub struct MergeBook {
    /// One chunk length: hits within this much time of a saving are the same bird.
    window_ms: i64,
    recent: Vec<Saving>,
}

impl MergeBook {
    pub fn new(chunk_seconds: u32) -> MergeBook {
        MergeBook { window_ms: chunk_seconds as i64 * 1000, recent: Vec::new() }
    }

    /// Follow a settings change without losing what is already remembered.
    pub fn set_window(&mut self, chunk_seconds: u32) {
        self.window_ms = chunk_seconds as i64 * 1000;
    }

    /// Forget savings older than the window; nothing can merge with them any more.
    pub fn forget_before(&mut self, now_ms: i64) {
        self.recent.retain(|s| now_ms - s.at_ms <= self.window_ms);
    }

    pub fn note(&mut self, detection: i64, sci: &str, at_ms: i64, source: i64) {
        self.forget_before(at_ms);
        self.recent.push(Saving { detection, sci: sci.to_string(), at_ms, source });
    }

    /// The row another microphone saved for this bird within one chunk length
    /// of `at_ms`, if there is one. A hit from the owning source itself does
    /// not merge: repeated chunks of one microphone are detections of their own.
    pub fn owner(&self, sci: &str, at_ms: i64, source: i64) -> Option<i64> {
        self.recent
            .iter()
            .filter(|s| s.sci == sci && s.source != source && (s.at_ms - at_ms).abs() <= self.window_ms)
            .map(|s| s.detection)
            .next()
    }

    #[cfg(test)]
    pub(crate) fn savings(&self) -> &[Saving] {
        &self.recent
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_five_cases() {
        let local = set(&["Haemorhous mexicanus", "Zenaida macroura"]);
        let ignored = set(&["Zenaida macroura", "Pica pica"]);
        let added = set(&["Gymnorhina tibicen", "Pica pica"]);
        let ctx = Ctx { cutoff: 0.7, local: &local, ignored: &ignored, added: &added };

        assert_eq!(decide("Haemorhous mexicanus", 0.69, &ctx), Verdict::Below);
        assert_eq!(decide("Haemorhous mexicanus", 0.70, &ctx), Verdict::Keep);
        // ignored wins over local
        assert_eq!(decide("Zenaida macroura", 0.9, &ctx), Verdict::Ignored);
        // ignored wins over added
        assert_eq!(decide("Pica pica", 0.9, &ctx), Verdict::Ignored);
        // added lets a non-local bird through
        assert_eq!(decide("Gymnorhina tibicen", 0.9, &ctx), Verdict::Keep);
        // not local, not added
        assert_eq!(decide("Dacelo novaeguineae", 0.9, &ctx), Verdict::NotLocal);
    }

    #[test]
    fn empty_location_list_filters_nothing() {
        let empty = HashSet::new();
        let ctx = Ctx { cutoff: 0.7, local: &empty, ignored: &empty, added: &empty };
        assert_eq!(decide("Dacelo novaeguineae", 0.9, &ctx), Verdict::Keep);
    }

    #[test]
    fn human_neighbours() {
        assert_eq!(
            human_mask(&[false, false, true, false, false]),
            vec![false, true, true, true, false]
        );
        assert_eq!(human_mask(&[true]), vec![true]);
        assert!(human_mask(&[]).is_empty());
    }

    #[test]
    fn rescore_is_identity_at_same_sensitivity() {
        let p = rescore(0.8151, 1.25, 1.25);
        assert!((p - 0.8151).abs() < 1e-4);
        // lower sensitivity value -> steeper slope -> confident scores get more confident
        assert!(rescore(0.8151, 1.25, 1.0) > 0.8151);
    }

    fn book() -> MergeBook {
        MergeBook::new(15) // 15-second chunks, like the default device
    }

    #[test]
    fn a_hit_for_the_same_bird_from_another_source_merges_within_one_chunk() {
        let mut b = book();
        b.note(7, "Pica pica", 1_000, 1);
        // the second microphone heard it 4 seconds later
        assert_eq!(b.owner("Pica pica", 5_000, 2), Some(7));
        // the first source may be the later hearer too: merging works both ways
        assert_eq!(b.owner("Pica pica", 500, 2), Some(7));
        assert_eq!(b.owner("Pica pica", 15_999, 2), Some(7), "exactly one chunk length still merges");
    }

    #[test]
    fn hits_outside_the_window_or_from_the_same_source_do_not_merge() {
        let mut b = book();
        b.note(7, "Pica pica", 1_000, 1);
        // one chunk length plus a blink is a fresh detection
        assert_eq!(b.owner("Pica pica", 16_001, 2), None);
        // the owning source's own next chunk is a detection of its own
        assert_eq!(b.owner("Pica pica", 2_000, 1), None);
        // a different bird is never merged
        assert_eq!(b.owner("Bubo bubo", 2_000, 2), None);
    }

    #[test]
    fn the_first_source_to_be_saved_owns_the_row() {
        let mut b = book();
        b.note(11, "Pica pica", 1_000, 2); // the garden microphone was first
        b.note(12, "Pica pica", 6_000, 3); // a third microphone chimed in
        // a later hit from source 1 merges into row 11, the first one saved
        assert_eq!(b.owner("Pica pica", 8_000, 1), Some(11));
        // ...and so does another hit from the third microphone
        assert_eq!(b.owner("Pica pica", 9_000, 3), Some(11));
        assert_eq!(b.savings().len(), 2);
    }

    #[test]
    fn old_savings_are_forgotten() {
        let mut b = book();
        b.note(7, "Pica pica", 0, 1);
        b.forget_before(30_000);
        assert!(b.savings().is_empty());
        assert_eq!(b.owner("Pica pica", 30_001, 2), None);
        // a window change keeps what is still in range
        b.note(8, "Pica pica", 0, 1);
        b.set_window(3);
        assert_eq!(b.owner("Pica pica", 2_000, 2), Some(8));
        assert_eq!(b.owner("Pica pica", 4_000, 2), None);
    }
}
