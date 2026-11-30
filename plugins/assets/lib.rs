//! Asset plugin library: FBX import, the cooked `.mnec` mesh format, the
//! bounded asynchronous asset runtime, and the export content step.

pub mod cooked;
pub mod export;
pub mod fbx;
pub mod runtime;

pub use export::AssetContentProvider;
