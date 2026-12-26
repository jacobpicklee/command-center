//! System state reported through callbacks, and changed on request.
//!
//! `disks` and `load` only answer when asked. Each other service calls back once soon after `start` and then only when its state differs. Callbacks arrive on
//! the service's own thread or a Windows thread, never inside a method call. `Drop` unregisters everything.

pub mod audio;
pub mod bluetooth;
pub mod disks;
pub mod load;
pub mod media;
pub mod monitors;
pub mod network;
pub mod session;
mod shared;
