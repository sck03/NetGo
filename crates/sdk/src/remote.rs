//! Native ABI adapters around the safe, shared remote session runtime.
pub mod callbacks;
pub mod ffi;
pub use netgo_core::remote::{device, engine, files, input, ports, wire};
#[cfg(test)]
mod tests;
