//! The small toolkit every visible part of command-center is built on: drawing, windows, the module
//! system, config, menus and text input.
//!
//! Three rules keep it simple:
//! - One thread owns every window and module. Other threads talk to it through a [`Poster`].
//! - Windows callbacks only queue events. Modules run from the main loop, so a module method is never
//!   entered while another one is running.
//! - Nothing redraws by itself. A module changes its state and calls [`Surface::draw`].

mod app;
mod canvas;
mod config;
mod desktop;
mod field;
mod fullscreen;
mod geometry;
mod grab;
mod hotkey;
mod menu;
mod monitor;
mod page;
mod queue;
pub mod shot;
mod surface;
pub mod theme;
mod tip;
mod widget;
mod widgets;

pub use app::{Action, App, Capture, Ctx, Event, Module, ModuleDef, ModuleInfo, Part, Playing, Poster, State, System};
pub use canvas::{Bitmap, Canvas, Dib, Style, Weight, measure, paragraph_height};
pub use cc_base::{Callback, Image, log};
pub use config::{Config, GameAccount, Games, Hotkeys, Modules, Music, WidgetPlace, Widgets};
pub use field::{TextField, copy_text};
pub use fullscreen::fullscreen_in_front;
pub use geometry::{PxRect, Rect};
pub use hotkey::Hotkey;
pub use menu::{Item, Menu, Outcome, popup_rect};
pub use monitor::{Monitor, at_cursor, monitors, primary};
pub use page::{Page, PageIcon, PageInput, Section};
pub use queue::{Button, Id, Input, SurfaceId};
pub use surface::{Edge, Kind, Surface};
pub use theme::Color;
pub use tip::Tip;
pub use widget::{Widget, WidgetInput, WidgetPicture};
pub use widgets::Look;
pub use windows::core::Result;
