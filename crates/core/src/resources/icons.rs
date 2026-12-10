use serde::Serialize;

/// An image of one's own, uploaded to be a device's or an access group's icon (#225), as the router
/// keeps it: a square PNG of at most 256 pixels a side that it encoded itself. Nobody sets it: it is
/// named by the SHA-256 of that PNG, and kept while any revision names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct UploadedIcon {
    /// The SHA-256 of the PNG kept, in lowercase hex: where it is served, `GET /icons/{hash}`.
    #[schema(example = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08")]
    pub id: String,
    pub status: UploadedIconStatus,
}

/// What the router keeps of an uploaded image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct UploadedIconStatus {
    /// The name a device's or an access group's `spec.icon` takes to show it: `upload:` and its hash.
    #[schema(example = "upload:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08")]
    pub icon: String,
}

impl UploadedIcon {
    pub fn new(hash: String) -> Self {
        let icon = format!("{}{hash}", crate::state::icons::UPLOAD);
        UploadedIcon { id: hash, status: UploadedIconStatus { icon } }
    }
}
