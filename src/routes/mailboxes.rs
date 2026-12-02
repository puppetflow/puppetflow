use laravel::prelude::*;

use crate::http::handlers::mailboxes::{self, mailbox_emails};

pub fn web(route: &mut Router) {
    route.get("/mailboxes", mailboxes::index);
    route.post("/mailboxes", mailboxes::store);
    route.delete("/mailboxes/bulk-delete", mailboxes::destroy_batch);
    route.put("/mailboxes/{mailbox}", mailboxes::update);
    route.delete("/mailboxes/{mailbox}", mailboxes::destroy);
    route.get("/mailboxes/{mailbox}/watcher-usages", mailboxes::watcher_usages);
    route.get("/mailboxes/{mailbox}/emails", mailbox_emails::index);
    route.get("/mailbox-emails/{email}", mailbox_emails::show);
    route.post("/mailbox-emails/{email}/read", mailbox_emails::mark_read);
    route.post("/mailbox-emails/{email}/unread", mailbox_emails::mark_unread);
    route.delete("/mailbox-emails/{email}", mailbox_emails::destroy);
}
