use laravel::prelude::*;

use crate::services::storage::uploads::{self, UploadDelivery};

pub async fn show(Params(path): Params<String>) -> laravel::Result<Response> {
    match uploads::delivery(&path).await?.or_abort(404)? {
        UploadDelivery::File(file) => Ok(file
            .into_response()
            .with_headers([("x-content-type-options", "nosniff")])),
        UploadDelivery::Redirect(url) => Ok(Redirect::to(url).into_response()),
    }
}
