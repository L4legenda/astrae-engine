//! Shared interactive UI primitives built on top of [`crate::theme`] and
//! [`crate::effects`]. Screens compose these instead of reimplementing hover,
//! focus and painting behaviour.

pub mod button;
pub mod color;
pub mod empty;
pub mod fields;
pub mod focus;
pub mod icon;
pub mod input;
pub mod menu;
pub mod modal;
pub mod number;
pub mod panel;
pub mod region;
pub mod surface;
pub mod text;
pub mod tile;
pub mod title_bar;
pub mod toggle;
pub mod transport;
