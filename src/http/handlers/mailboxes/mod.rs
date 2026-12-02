pub mod mailbox_emails;
mod mailboxes;

pub use mailboxes::{destroy, destroy_batch, index, store, update, watcher_usages};
