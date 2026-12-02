use serde::{Deserialize, Serialize};

use crate::models::MediaFolder;

/// Where a media asset or folder lives: owner, visibility, team and parent folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaLocation {
    pub user_id: String,
    pub visibility: String,
    pub team_id: Option<String>,
    pub folder_id: Option<String>,
}

impl MediaLocation {
    pub fn new(
        user_id: impl Into<String>,
        visibility: impl Into<String>,
        team_id: Option<String>,
        folder_id: Option<String>,
    ) -> Self {
        Self {
            user_id: user_id.into(),
            visibility: visibility.into(),
            team_id,
            folder_id,
        }
    }

    pub fn from_folder(folder: &MediaFolder) -> Self {
        Self::new(
            &folder.user_id,
            &folder.visibility,
            folder.team_id.clone(),
            Some(folder.id.clone()),
        )
    }

    pub fn matches_folder(&self, folder: &MediaFolder) -> bool {
        folder.user_id == self.user_id && folder.visibility == self.visibility && folder.team_id == self.team_id
    }
}
