//! The frame governor and its minilab (docs/PLAN_2_1_FRAME_GOVERNOR.md).
//!
//! - `sim`: a model of the pipeline, event by event on one clock: the game (CPU then GPU time per frame, the GPU throttle), the host's
//!   grid, the intake, the encoder, the network and the decoder, the headset's ticks and its pick, the tracking samples on their way back.
//!   Every stage is a mock: a duration drawn from the scenario. No GPU, no headset.
//! - `floor`: today's pacing rules behind the `sim::Policy` interface, ported from `ovrshim/driver.cpp` (`WaitForVsync`),
//!   `tools/host/src/pipeline.rs` and `phase.rs` with their constants. The floor the governor must beat.
//! - `governor`: the new policy.
//! - `metrics`: the reward, computed from what the modelled headset shows.
//! - `scenario`: phases of game load with Gaussian spreads, the network, the headset; seeded.
pub mod floor;
pub mod governor;
pub mod metrics;
pub mod outcomes;
pub mod rng;
pub mod scenario;
pub mod sim;
