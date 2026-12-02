use laravel::prelude::*;

pub fn web(_route: &mut Router) {
    // GET    /library/items                                       library.items               Library\LibraryController@index
    // POST   /library/blueprints/{namespace}/import               library.blueprints.import   Library\LibraryController@import
    // POST   /library/blueprints/{namespace}/upvote               library.blueprints.upvote   Library\LibraryController@upvote
}
