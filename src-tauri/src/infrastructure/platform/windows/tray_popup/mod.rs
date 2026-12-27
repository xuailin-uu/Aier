#[cfg(all(windows, feature = "desktop"))]
mod canvas;
#[cfg(all(windows, feature = "desktop"))]
mod controller;
mod icons;
mod layout;
mod model;
#[cfg(all(windows, feature = "desktop"))]
mod native;
#[cfg(all(windows, feature = "desktop"))]
mod paint;
mod palette;
#[cfg(all(windows, feature = "desktop"))]
pub(crate) use {controller::show, model::Action, native::dismiss};
