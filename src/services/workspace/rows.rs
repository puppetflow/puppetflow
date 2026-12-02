use laravel::prelude::*;

use crate::models::{User, Workspace};

/// Locks the users in id order, so concurrent identity changes always lock in the same order.
pub async fn users(ids: &[Option<&str>]) -> laravel::Result<Vec<User>> {
    let ids = sorted(ids);

    User::query()
        .filter(User::id.is_in(&ids))
        .order_by(User::id.asc())
        .lock_for_update()
        .get()
        .await
}

pub async fn workspaces(ids: &[Option<&str>]) -> laravel::Result<Vec<Workspace>> {
    let ids = sorted(ids);

    Workspace::query()
        .filter(Workspace::id.is_in(&ids))
        .order_by(Workspace::id.asc())
        .lock_for_update()
        .get()
        .await
}

pub async fn workspace(id: &str) -> laravel::Result<Workspace> {
    workspaces(&[Some(id)]).await?.into_iter().next().or_abort(404)
}

pub fn find<'a>(users: &'a [User], id: Option<&str>) -> Option<&'a User> {
    let id = id?;

    users.iter().find(|user| user.id == id)
}

fn sorted(ids: &[Option<&str>]) -> Vec<String> {
    let mut ids: Vec<String> = ids
        .iter()
        .flatten()
        .filter(|id| !id.is_empty())
        .map(|id| (*id).to_owned())
        .collect();
    ids.sort_unstable();
    ids.dedup();

    ids
}
