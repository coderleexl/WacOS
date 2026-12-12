//! Pure policy for the local passive-transparent-surface initialization patch.
//! Kept independent of X11 handles so the scope and atom merge can be tested
//! without connecting to a display or asserting compositor behavior.

pub(crate) fn needs_transparent_init(
    transparent: bool,
    inactive_tool: bool,
    depth: u8,
    true_color: bool,
    rgb_masks: [u32; 3],
) -> bool {
    transparent
        && inactive_tool
        && depth == 32
        && true_color
        && rgb_masks.into_iter().all(|mask| mask != 0)
        && (rgb_masks[0] | rgb_masks[1] | rgb_masks[2]) != u32::MAX
}

/// Only an unmapped, withdrawn window accepts direct initial EWMH state.
/// An unmapped Iconic/Normal window is still owned by the WM state machine.
pub(crate) fn is_withdrawn(unmapped: bool, wm_state: Option<&[u32]>) -> bool {
    // ICCCM WM_STATE is exactly [state, icon_window]. A malformed existing
    // property is unknown ownership, not evidence that the WM withdrew it.
    unmapped && matches!(wm_state, None | Some([0, _]))
}

/// Preserve all unrelated atoms and their order, including duplicate unrelated
/// atoms. Normalize only the mutually exclusive ABOVE/BELOW level pair.
pub(crate) fn level_atoms(
    mut existing: Vec<u32>,
    above: u32,
    below: u32,
    requested: Option<u32>,
) -> Vec<u32> {
    existing.retain(|atom| *atom != above && *atom != below);
    if let Some(atom) = requested {
        debug_assert!(atom == above || atom == below);
        existing.push(atom);
    }
    existing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_scope_requires_actual_transparent_pixel_bits_and_passive_tool() {
        let rgb = [0xff0000, 0xff00, 0xff];
        assert!(needs_transparent_init(true, true, 32, true, rgb));
        assert!(!needs_transparent_init(false, true, 32, true, rgb));
        assert!(!needs_transparent_init(true, false, 32, true, rgb));
        assert!(!needs_transparent_init(true, true, 24, true, rgb));
        assert!(!needs_transparent_init(true, true, 32, false, rgb));
        assert!(!needs_transparent_init(
            true,
            true,
            32,
            true,
            [0xffff0000, 0xff00, 0xff]
        ));
        assert!(!needs_transparent_init(
            true,
            true,
            32,
            true,
            [0, 0xff00, 0xff]
        ));
        // The pixel need not be the usual 8:8:8:8 layout to clear alpha to zero.
        assert!(needs_transparent_init(
            true,
            true,
            32,
            true,
            [0x3ff00000, 0xffc00, 0x3ff]
        ));
    }

    #[test]
    fn normal_and_iconic_wm_states_are_not_treated_as_withdrawn() {
        assert!(is_withdrawn(true, None));
        assert!(is_withdrawn(true, Some(&[0, 0])));
        assert!(is_withdrawn(true, Some(&[0, 123])));
        assert!(!is_withdrawn(true, Some(&[1, 0])));
        assert!(!is_withdrawn(true, Some(&[3, 0])));
        assert!(!is_withdrawn(true, Some(&[])));
        assert!(!is_withdrawn(true, Some(&[0])));
        assert!(!is_withdrawn(true, Some(&[0, 0, 0])));
        assert!(!is_withdrawn(false, None));
        assert!(!is_withdrawn(false, Some(&[0, 0])));
    }

    #[test]
    fn changing_level_preserves_unrelated_state_and_normal_removes_both() {
        let input = vec![10, 2, 20, 1, 10, 1];
        let above = level_atoms(input, 1, 2, Some(1));
        assert_eq!(above, [10, 20, 10, 1]);
        let below = level_atoms(above, 1, 2, Some(2));
        assert_eq!(below, [10, 20, 10, 2]);
        assert_eq!(level_atoms(below, 1, 2, None), [10, 20, 10]);
    }

    #[test]
    fn first_seed_and_repeated_level_merge_are_idempotent() {
        assert!(level_atoms(vec![], 1, 2, None).is_empty());
        let initial = level_atoms(vec![], 1, 2, Some(1));
        assert_eq!(initial, [1]);
        assert_eq!(level_atoms(initial.clone(), 1, 2, Some(1)), initial);
    }
}
