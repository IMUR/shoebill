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
}
