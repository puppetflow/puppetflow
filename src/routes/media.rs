use laravel::prelude::*;

pub fn web(_route: &mut Router) {
    // GET    /media-library                                       media.index             Media\MediaAssetController@index
    // GET    /media-library/suggestions                           media.suggestions       Media\MediaAssetController@suggestions
    // GET    /media-library/picker                                media.picker            Media\MediaAssetController@picker
    // POST   /media-library/files                                 media.store             Media\MediaAssetController@store
    // POST   /media-library/uploads                               media.uploads.initiate  Media\MediaAssetController@initiateUpload
    // POST   /media-library/uploads/{reservation}/complete        media.uploads.complete  Media\MediaAssetController@completeUpload
    // DELETE /media-library/uploads/{reservation}                 media.uploads.cancel    Media\MediaAssetController@cancelUpload
    // POST   /media-library/batch-delete                          media.destroyBatch      Media\MediaAssetController@destroyBatch
    // PATCH  /media-library/media/{mediaAsset}/move               media.move              Media\MediaAssetController@move
    // PATCH  /media-library/media/{mediaAsset}                    media.update            Media\MediaAssetController@update
    // GET    /media-library/media/{mediaAsset}/content            media.content           Media\MediaAssetController@content
    // PATCH  /media-library/media/{mediaAsset}/content            media.content.update    Media\MediaAssetController@updateContent
    // GET    /media-library/media/{mediaAsset}/download           media.download          Media\MediaAssetController@download
    // GET    /media-library/media/{mediaAsset}/preview            media.preview           Media\MediaAssetController@preview
    // GET    /media-library/media/{mediaAsset}/thumbnail          media.thumbnail         Media\MediaAssetController@thumbnail
    // DELETE /media-library/media/{mediaAsset}                    media.destroy           Media\MediaAssetController@destroy
    // POST   /media-library/folders                               media-folders.store     Media\MediaFolderController@store
    // PUT|PATCH /media-library/folders/{mediaFolder}              media-folders.update    Media\MediaFolderController@update
    // PATCH  /media-library/folders/{mediaFolder}/move            media-folders.move      Media\MediaFolderController@move
    // DELETE /media-library/folders/{mediaFolder}                 media-folders.destroy   Media\MediaFolderController@destroy
}
