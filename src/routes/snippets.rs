use laravel::prelude::*;

pub fn web(_route: &mut Router) {
    // GET    /snippets                                            snippets.index                Snippet\SnippetController@index
    // GET    /snippets/suggestions                                snippets.suggestions          Snippet\SnippetController@suggestions
    // GET    /snippets/groups                                     snippets.groups               Snippet\SnippetController@groups
    // POST   /snippets/export                                     snippets.export               Snippet\SnippetController@export
    // POST   /snippets                                            snippets.store                Snippet\SnippetController@store
    // DELETE /snippets/bulk-delete                                snippets.bulk-delete          Snippet\SnippetController@destroyBatch
    // PUT    /snippets/{snippet}                                  snippets.update               Snippet\SnippetController@update
    // POST   /snippets/{snippet}/publish                          snippets.publish              Snippet\SnippetController@publish
    // POST   /snippets/{snippet}/unpublish                        snippets.unpublish            Snippet\SnippetController@unpublish
    // GET    /snippets/{snippet}/versions                         snippets.versions.index       Snippet\SnippetVersionController@index
    // GET    /snippets/{snippet}/versions/{snippetVersion}        snippets.versions.show        Snippet\SnippetVersionController@show
    // POST   /snippets/{snippet}/versions/{snippetVersion}/restore  snippets.versions.restore   Snippet\SnippetVersionController@restore
    // POST   /snippets/{snippet}/versions/{snippetVersion}/publish  snippets.versions.publish   Snippet\SnippetVersionController@publish
    // DELETE /snippets/{snippet}                                  snippets.destroy              Snippet\SnippetController@destroy
    // GET    /snippets/{snippet}/usages                           snippets.usages               Snippet\SnippetController@usages
    // POST   /snippets/{snippet}/library-check-update             snippets.library.checkUpdate  Snippet\SnippetController@checkLibrarySourceUpdate
    // POST   /snippets/{snippet}/library-update                   snippets.library.update       Snippet\SnippetController@updateLibrarySource
}
