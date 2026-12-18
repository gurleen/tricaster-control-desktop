//! Everything that knows the TriCaster's wire format and API.

pub mod connection;
pub mod library;
pub mod mixer;
pub mod player;
pub mod shortcut;
pub mod sources;
pub mod video;
pub mod vu;
mod xml;

pub use connection::{Connection, Endpoint, Event, Link, Status};
pub use mixer::Channel;
pub use player::Player;
pub use shortcut::{PlayerCommand, Shortcut};
