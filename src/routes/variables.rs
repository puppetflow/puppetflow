use laravel::prelude::*;

pub fn web(_route: &mut Router) {
    // GET    /variables                       variables.index         UserVariable\UserVariableController@index
    // POST   /variables                       variables.store         UserVariable\UserVariableController@store
    // POST   /variables/import                variables.import        UserVariable\UserVariableController@import
    // DELETE /variables/bulk-delete           variables.bulk-delete   UserVariable\UserVariableController@destroyBatch
    // GET    /variables/suggestions           variables.suggestions   UserVariable\UserVariableController@suggestions
    // GET    /variables/{variable}            variables.show          UserVariable\UserVariableController@show
    // PUT    /variables/{variable}            variables.update        UserVariable\UserVariableController@update
    // GET    /variables/{variable}/usages     variables.usages        UserVariable\UserVariableController@usages
    // DELETE /variables/{variable}            variables.destroy       UserVariable\UserVariableController@destroy
}
