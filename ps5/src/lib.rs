//! vimp-ps5-bridge: a player on a jailbroken PS5 in a VI:MP server (docs/PS5.md).
//!
//! The PS5 runs the community's game side for GTA VI (Leonida Duo), which reads the player inside the game and shows
//! the others; it speaks SXB1 over the local network (`sxb1`). This program joins the server as a VI:MP client for
//! that player and moves the states between the two (`bridge`). It runs on any computer on the PS5's network.

pub mod bridge;
pub mod companion;
pub mod servers;
pub mod sxb1;
