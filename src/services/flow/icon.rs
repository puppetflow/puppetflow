use laravel::db;
use laravel::http::UploadedFile;

use crate::models::Flow;
use crate::services::flow::persistence::icon_upload_dir;
use crate::services::storage::uploads;

/// Replaces the flow's icon with an uploaded image, removing the stored file if the update fails.
pub async fn update(flow: &mut Flow, file: &UploadedFile) -> laravel::Result<()> {
    let old_path = flow.icon_upload_path.clone();
    let filename = uploads::store_raster_image(file, &icon_upload_dir(flow)).await?;

    let flow_id = flow.id.clone();
    let stored = filename.clone();
    let result = db::transaction(async move |_| {
        Flow::query()
            .filter(Flow::id.eq(&flow_id))
            .update_values(db::values! {
                icon_type: "upload",
                icon_value: None::<String>,
                icon_upload_path: Some(stored.as_str()),
            })
            .await?;
        Ok(())
    })
    .await;

    if let Err(error) = result {
        let persisted = Flow::query()
            .filter(Flow::id.eq(&flow.id))
            .filter(Flow::icon_upload_path.eq(&filename))
            .exists()
            .await
            .unwrap_or_else(|verification| {
                tracing::error!(error = %verification, "Unable to verify the flow icon update.");
                true
            });
        if !persisted && let Err(cleanup) = uploads::delete(&filename).await {
            tracing::error!(error = %cleanup, "Unable to delete an orphaned flow icon.");
        }
        return Err(error);
    }

    flow.icon_type = "upload".to_owned();
    flow.icon_value = None;
    flow.icon_upload_path = Some(filename.clone());
    if old_path.as_deref() != Some(filename.as_str()) {
        delete_file(old_path.as_deref()).await;
    }

    Ok(())
}

/// Resets the flow's icon to the default emoji and deletes any uploaded image.
pub async fn remove(flow: &mut Flow) -> laravel::Result<()> {
    let old_path = flow.icon_upload_path.clone();
    flow.update()
        .icon_type("emoji".to_owned())
        .icon_value(None::<String>)
        .icon_color(None::<String>)
        .icon_upload_path(None::<String>)
        .await?;
    delete_file(old_path.as_deref()).await;

    Ok(())
}

async fn delete_file(path: Option<&str>) {
    let Some(path) = path else {
        return;
    };
    if let Err(error) = uploads::delete(path).await {
        tracing::error!(%error, "Unable to delete a flow icon.");
    }
}
