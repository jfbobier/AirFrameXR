//! One opt-in at stream start. Omit the field entirely for legacy peers.
pub fn negotiate(supported: Option<bool>, hmd_debug: bool) -> Option<bool> {
    (supported == Some(true) && hmd_debug).then_some(true)
}

#[cfg(test)]
mod tests {
    use super::negotiate;

    #[test]
    fn only_an_enabled_hmd_with_a_capable_client_requests_details() {
        for support in [None, Some(false), Some(true)] {
            assert_eq!(negotiate(support, false), None);
            assert_eq!(negotiate(support, true), support.filter(|&enabled| enabled));
        }
    }
}
