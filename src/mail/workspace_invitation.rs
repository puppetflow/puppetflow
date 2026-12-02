use laravel::mail::{Mailable, Message};
use laravel::view::{data, view};

use super::MailBranding;
use crate::models::{User, Workspace, WorkspaceInvitation};

pub struct WorkspaceInvitationMail {
    pub email: String,
    pub workspace_name: String,
    pub inviter_name: String,
    pub accept_url: String,
    branding: MailBranding,
}

impl WorkspaceInvitationMail {
    pub async fn new(invitation: &WorkspaceInvitation, workspace: &Workspace, inviter: &User) -> laravel::Result<Self> {
        Ok(Self {
            email: invitation.email.clone(),
            workspace_name: workspace.name.clone(),
            inviter_name: inviter.name.clone(),
            accept_url: laravel::url::to(&format!("/register?invitation={}", invitation.token)),
            branding: MailBranding::current().await?,
        })
    }
}

impl Mailable for WorkspaceInvitationMail {
    fn build(&self) -> laravel::Result<Message> {
        let data = data! {
            branding => self.branding.branding,
            logo_url => self.branding.logo_url,
            email => self.email,
            workspace_name => self.workspace_name,
            inviter_name => self.inviter_name,
            accept_url => self.accept_url,
        };

        Ok(Message::new()
            .subject(format!(
                "You've been invited to join {} on {}",
                self.workspace_name, self.branding.branding.name
            ))
            .html(view("emails.workspace-invitation", data.clone()))
            .text(view("emails.workspace-invitation-text", data)))
    }
}
