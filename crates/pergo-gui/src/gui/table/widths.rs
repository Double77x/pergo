//! Table column width fitting and resize rules.

use super::MAX_WIDTH;

/// Scale widths to fill `available`, keeping each width at or above its minimum.
/// Returns the minimum widths when even they do not fit.
pub(in crate::gui) fn fit_widths(base: &[f32], mins: &[f32], available: f32) -> Vec<f32> {
    let n = base.len().min(mins.len());
    if n == 0 {
        return Vec::new();
    }
    let sum_min: f32 = mins.iter().take(n).sum();
    if available <= sum_min {
        return mins.iter().take(n).copied().collect();
    }
    let base: Vec<f32> = base
        .iter()
        .zip(mins)
        .take(n)
        .map(|(b, m)| b.max(*m))
        .collect();
    let mut widths = base.clone();
    let mut locked = vec![false; n];
    loop {
        let locked_sum: f32 = widths
            .iter()
            .zip(&locked)
            .filter(|(_, l)| **l)
            .map(|(w, _)| *w)
            .sum();
        let free_base: f32 = base
            .iter()
            .zip(&locked)
            .filter(|(_, l)| !**l)
            .map(|(b, _)| *b)
            .sum();
        if free_base <= 0.0 {
            break;
        }
        let factor = (available - locked_sum) / free_base;
        let mut changed = false;
        for i in 0..n {
            if locked[i] {
                continue;
            }
            let candidate = base[i] * factor;
            if candidate < mins[i] {
                locked[i] = true;
                widths[i] = mins[i];
                changed = true;
            }
        }
        if !changed {
            for i in 0..n {
                if !locked[i] {
                    widths[i] = base[i] * factor;
                }
            }
            break;
        }
    }
    widths
}

/// Resize one column to `proposed` without changing the other columns. The
/// table scrolls sideways when the total is wider than the card.
pub(in crate::gui) fn resize_widths(
    base: &[f32],
    mins: &[f32],
    idx: usize,
    proposed: f32,
) -> Vec<f32> {
    let mut out = base.to_vec();
    if idx < out.len() && idx < mins.len() {
        out[idx] = proposed.clamp(mins[idx], MAX_WIDTH);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{fit_widths, resize_widths};

    #[test]
    fn fit_scales_widths_to_available_space() {
        let widths = fit_widths(&[200.0, 200.0], &[50.0, 50.0], 500.0);
        assert_eq!(widths, vec![250.0, 250.0]);
    }

    #[test]
    fn fit_keeps_minimum_widths() {
        let widths = fit_widths(&[400.0, 50.0], &[50.0, 50.0], 300.0);
        assert!((widths[0] - 250.0).abs() < 0.01);
        assert_eq!(widths[1], 50.0);
    }

    #[test]
    fn fit_falls_back_to_minimums_when_space_is_too_small() {
        let widths = fit_widths(&[200.0, 200.0], &[90.0, 70.0], 100.0);
        assert_eq!(widths, vec![90.0, 70.0]);
    }

    #[test]
    fn resize_keeps_other_columns() {
        let widths = resize_widths(&[250.0, 250.0], &[50.0, 50.0], 0, 350.0);
        assert_eq!(widths, vec![350.0, 250.0]);
    }

    #[test]
    fn resize_can_exceed_available_width() {
        let widths = resize_widths(&[250.0, 250.0], &[50.0, 50.0], 0, 900.0);
        assert_eq!(widths, vec![900.0, 250.0]);
    }

    #[test]
    fn resize_respects_minimum_width() {
        let widths = resize_widths(&[250.0, 250.0], &[50.0, 200.0], 0, 10.0);
        assert_eq!(widths, vec![50.0, 250.0]);
    }
}
