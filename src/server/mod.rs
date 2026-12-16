//! In-process engine surface for the native app: config, card detection,
//! storage paths and the background-job runner. The HTTP dev server, its HTML
//! template and the pick-path plumbing were removed in the
//! native egui app is the only product surface and calls these modules
//! directly — no socket, no WebView, no second UI to drift.

pub mod config;
pub mod detect;
pub mod paths;
pub mod runner;
