backed_enum! {
    pub enum FlowRunArtifactTypeEnum {
        Screenshots = "screenshots",
        Downloads = "downloads",
        Downloading = "downloading",
        Recording = "recording",
        Tmp = "tmp",
    }
}

impl FlowRunArtifactTypeEnum {
    pub const EXPORTABLES: [Self; 3] = [Self::Screenshots, Self::Downloads, Self::Recording];

    /// Types listable via /artifacts/{type}; recording has its own /recording route.
    pub const ARTIFACT_API_TYPES: [Self; 2] = [Self::Screenshots, Self::Downloads];

    pub const fn is_exportable(self) -> bool {
        matches!(self, Self::Screenshots | Self::Downloads | Self::Recording)
    }

    pub fn exportable_values() -> Vec<&'static str> {
        Self::EXPORTABLES.iter().map(|case| case.value()).collect()
    }

    pub fn artifact_api_values() -> Vec<&'static str> {
        Self::ARTIFACT_API_TYPES.iter().map(|case| case.value()).collect()
    }
}
