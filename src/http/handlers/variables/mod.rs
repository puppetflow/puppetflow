mod delete;
mod pages;
mod usages;
mod write;

pub use delete::{destroy, destroy_batch};
pub use pages::{index, show, suggestions};
pub use usages::usages;
pub use write::{import, store, update};
