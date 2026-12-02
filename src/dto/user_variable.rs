use serde::Deserialize;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ImportVariableData {
    pub key: String,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportVariablesData {
    pub variables: Vec<ImportVariableData>,
    pub group: Option<String>,
    pub scope: String,
    pub team_id: Option<String>,
    pub user_id: Option<String>,
}

impl ImportVariablesData {
    pub fn from_validated(validated: serde_json::Value) -> serde_json::Result<Self> {
        #[derive(Deserialize)]
        struct Validated {
            variables: Vec<ImportVariableData>,
            #[serde(default)]
            group: Option<String>,
            #[serde(default)]
            scope: Option<String>,
            #[serde(default)]
            team_id: Option<String>,
            #[serde(default)]
            user_id: Option<String>,
        }

        let validated: Validated = serde_json::from_value(validated)?;

        Ok(Self {
            variables: validated.variables,
            group: validated.group,
            scope: validated.scope.unwrap_or_else(|| "user".to_owned()),
            team_id: validated.team_id,
            user_id: validated.user_id,
        })
    }

    /// The owner the import assigns, when the request named one.
    pub fn owner_data(&self) -> Option<&str> {
        self.user_id.as_deref()
    }
}
