use laravel::prelude::*;

pub fn web(_route: &mut Router) {
    // GET    /ai-models                       ai-models.index          AiModel\AiModelController@index
    // GET    /ai-models/suggestions           ai-models.suggestions    AiModel\AiModelController@suggestions
    // GET    /ai-models/setup-status          ai-models.setup-status   AiModel\AiModelController@setupStatus
    // GET    /ai-models/discover              ai-models.discover       AiModel\AiModelController@discover  [Throttle::per_minute(30)]
    // POST   /ai-models                       ai-models.store          AiModel\AiModelController@store
    // DELETE /ai-models/bulk-delete           ai-models.bulk-delete    AiModel\AiModelController@destroyBatch
    // GET    /ai-models/{aiModel}             ai-models.show           AiModel\AiModelController@show
    // PUT    /ai-models/{aiModel}             ai-models.update         AiModel\AiModelController@update
    // DELETE /ai-models/{aiModel}             ai-models.destroy        AiModel\AiModelController@destroy
    // GET    /ai-models/{aiModel}/usages      ai-models.usages         AiModel\AiModelController@usages
}
