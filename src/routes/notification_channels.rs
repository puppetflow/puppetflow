use laravel::prelude::*;

pub fn web(_route: &mut Router) {
    // GET    /channels                        channels.index           NotificationChannel\NotificationChannelController@index
    // GET    /channels/suggestions            channels.suggestions     NotificationChannel\NotificationChannelController@suggestions
    // GET    /channels/setup-status           channels.setup-status    NotificationChannel\NotificationChannelController@setupStatus
    // POST   /channels                        channels.store           NotificationChannel\NotificationChannelController@store
    // DELETE /channels/bulk-delete            channels.bulk-delete     NotificationChannel\NotificationChannelController@destroyBatch
    // GET    /channels/{channel}              channels.show            NotificationChannel\NotificationChannelController@show
    // PUT    /channels/{channel}              channels.update          NotificationChannel\NotificationChannelController@update
    // DELETE /channels/{channel}              channels.destroy         NotificationChannel\NotificationChannelController@destroy
    // GET    /channels/{channel}/usages       channels.usages          NotificationChannel\NotificationChannelController@usages
    // POST   /channels/{channel}/test         channels.test            NotificationChannel\NotificationChannelController@test
}
