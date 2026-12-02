use laravel::prelude::*;

use crate::http::handlers::media::{assets, folders, uploads};

pub fn web(route: &mut Router) {
    route.get("/media-library", assets::index);
    route.get("/media-library/suggestions", assets::suggestions);
    route.get("/media-library/picker", assets::picker);
    route.post("/media-library/files", assets::store);
    route.post("/media-library/uploads", uploads::initiate);
    route.post(
        "/media-library/uploads/{storage_upload_reservation}/complete",
        uploads::complete,
    );
    route.delete("/media-library/uploads/{storage_upload_reservation}", uploads::cancel);
    route.post("/media-library/batch-delete", assets::destroy_batch);
    route.patch("/media-library/media/{media_asset}/move", assets::r#move);
    route.patch("/media-library/media/{media_asset}", assets::update);
    route.get("/media-library/media/{media_asset}/content", assets::content);
    route.patch("/media-library/media/{media_asset}/content", assets::update_content);
    route.get("/media-library/media/{media_asset}/download", assets::download);
    route.get("/media-library/media/{media_asset}/preview", assets::preview);
    route.get("/media-library/media/{media_asset}/thumbnail", assets::thumbnail);
    route.delete("/media-library/media/{media_asset}", assets::destroy);
    route.post("/media-library/folders", folders::store);
    route.put("/media-library/folders/{media_folder}", folders::update);
    route.patch("/media-library/folders/{media_folder}", folders::update);
    route.patch("/media-library/folders/{media_folder}/move", folders::r#move);
    route.delete("/media-library/folders/{media_folder}", folders::destroy);
}
