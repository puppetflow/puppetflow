use laravel::console::{Console, command, escape_markup};
use laravel::container::Inject;
use laravel::foundation::Inspiring;

/// Display an inspiring quote
#[command("inspire")]
pub async fn inspire(console: &mut Console, inspiring: Inject<Inspiring>) {
    console.markup(format!("<fg=yellow>{}</>", escape_markup(inspiring.quote())));
}
