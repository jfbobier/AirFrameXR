//! One opt-in at stream start. Omit the field entirely for legacy peers.
pub fn negotiate(supported: Option<bool>, debug: bool, flag: Option<&str>) -> Option<bool> {
    (supported == Some(true) && (debug || flag == Some("1"))).then_some(true)
}

#[cfg(test)]
mod tests {
    use super::negotiate;

    #[test]
    fn debug_or_explicit_opt_in_requires_the_capability() {
        for support in [None, Some(false), Some(true)] {
            for debug in [false, true] {
                for flag in [None, Some("0"), Some("1"), Some("invalid")] {
                    let selected = negotiate(support, debug, flag);
                    if support != Some(true) {
                        assert_eq!(selected, None);
                    } else if debug || flag == Some("1") {
                        assert_eq!(selected, Some(true));
                    } else {
                        assert_eq!(selected, None);
                    }
                }
            }
        }
    }
}
