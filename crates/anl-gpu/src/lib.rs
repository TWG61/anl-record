//! Graphics card helpers.
//!
//! Windows: D3D11 devices, the BGRA -> NV12 conversion on the card (with region cropping)
//! and the cursor drawn on the card. Every platform: which cards exist and how busy the
//! processor and a card are, for the automatic encoder choice.

#[cfg(windows)]
mod d3d;
#[cfg(windows)]
pub use d3d::*;
#[cfg(windows)]
mod hybrid;
#[cfg(windows)]
pub use hybrid::{prefer_display_gpu, SCREEN_ON_OTHER_GPU};
#[cfg(windows)]
mod load;
#[cfg(windows)]
pub use load::{counter_tag, system_load};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{cards, system_load, Card};