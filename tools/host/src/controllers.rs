//! The controller the games are told (2.0.3, docs/PLAN_CONTROLLER_DPAD.md): VDXR offers a controller's own OpenXR interaction profile when the runtime's
//! `HmdModel` names it (12 = the Steam Frame: /interaction_profiles/valve/frame_controller_valve, with the d-pad, View and bumpers), and Touch otherwise.
//! One row per controller that has such a profile, keyed by what the connected client reports: its display name today (ALVR v20's handshake carries no
//! controller profile; this table is the one place to change when it does). Every other client is 0, Touch. A new controller is a row, never a code path;
//! the d-pad, View and bumper bits themselves are carried for every client whatever its row (tracking.rs).

/// (part of the client's display name, case ignored; VDXR's HmdModel value)
const TABLE: [(&str, u32); 1] = [("steam frame", 12)];

/// The model for a client's display name: its row's value, else 0 (Touch).
pub(crate) fn model_for(display_name: &str) -> u32 {
    let name = display_name.to_ascii_lowercase();
    TABLE.iter().find(|(key, _)| name.contains(key)).map(|(_, m)| *m).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_steam_frame_is_vdxr_model_12_and_every_other_client_touch() {
        assert_eq!(model_for("Steam Frame"), 12);
        assert_eq!(model_for("Valve STEAM FRAME (Ernie)"), 12);
        for other in ["Apple Vision Pro", "Oculus Quest3", "Meta Quest 3S", "", "Mock client"] {
            assert_eq!(model_for(other), 0, "{other}");
        }
    }
}
