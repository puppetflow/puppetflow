use laravel::prelude::*;

pub fn web(_route: &mut Router) {
    // GET    /mailboxes                                mailboxes.index           Mailbox\MailboxController@index
    // POST   /mailboxes                                mailboxes.store           Mailbox\MailboxController@store
    // DELETE /mailboxes/bulk-delete                    mailboxes.bulk-delete     Mailbox\MailboxController@destroyBatch
    // PUT    /mailboxes/{mailbox}                      mailboxes.update          Mailbox\MailboxController@update
    // DELETE /mailboxes/{mailbox}                      mailboxes.destroy         Mailbox\MailboxController@destroy
    // GET    /mailboxes/{mailbox}/watcher-usages       mailboxes.watcherUsages   Mailbox\MailboxController@watcherUsages
    // GET    /mailboxes/{mailbox}/emails               mailbox.emails.index      Mailbox\MailboxEmailController@index
    // GET    /mailbox-emails/{email}                   mailbox.emails.show       Mailbox\MailboxEmailController@show
    // POST   /mailbox-emails/{email}/read              mailbox.emails.read       Mailbox\MailboxEmailController@markRead
    // POST   /mailbox-emails/{email}/unread            mailbox.emails.unread     Mailbox\MailboxEmailController@markUnread
    // DELETE /mailbox-emails/{email}                   mailbox.emails.destroy    Mailbox\MailboxEmailController@destroy
}
