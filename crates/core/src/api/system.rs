//! `/api/v1/system`: the appliance itself: the installed firmware's version, whether it runs live
//! from the install stick and installing it onto the box's disk then, restarting it or returning it to
//! first boot (a factory reset), downloading its configuration file and restoring one
//! ([`crate::configuration`]), and the recovery, which a device alone with the box soon after it
//! booted may use to regain access ([`crate::recovery`]), with a factory reset or a restore.

use std::sync::Arc;

use axum::{
    Extension,
    extract::{DefaultBodyLimit, Multipart, State, multipart::MultipartRejection},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{
    caller::Caller,
    error::{ApiError, Json, Rejection},
};
use crate::{
    engine::{Brought, Engine},
    resources::{Author, Job, Recovery, RecoveryStatus, System},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new()
        .routes(routes!(get_system))
        .routes(routes!(restart))
        .routes(routes!(factory_reset))
        .routes(routes!(get_recovery))
        .routes(routes!(factory_reset_alone))
        .routes(routes!(download))
        .merge(
            OpenApiRouter::new()
                .routes(routes!(install))
                .routes(routes!(restore))
                .routes(routes!(restore_alone))
                .layer(DefaultBodyLimit::max(MOST_UPLOADED)),
        )
}

/// The largest configuration file a restore takes: far more than a store with years of History holds,
/// and few enough bytes that an upload before sign-in can't fill the box's memory.
const MOST_UPLOADED: usize = 256 * 1024 * 1024;

/// Read what the appliance knows about itself: the installed firmware's version, and whether the box
/// runs live, from the install stick. Whether an update exists is not known yet; it needs signed
/// release metadata, which comes later.
#[utoipa::path(get, path = "/system", tag = "system", responses((status = 200, body = System)))]
async fn get_system(State(engine): State<Arc<Engine>>) -> Json<System> {
    Json(engine.system().await)
}

/// Restart the box, keeping everything. It answers once the box has started going down: every
/// client then loses the appliance until it is back, signed in still. It is no revision.
#[utoipa::path(
    post,
    path = "/system/restart",
    tag = "system",
    responses(
        (status = 202, description = "The box is restarting"),
        (status = 401, description = "Nobody is signed in, such as before the admin password is saved", body = ApiError),
        (status = 422, description = "The appliance can't reach its hardware right now (`no_hal`)", body = ApiError)
    )
)]
async fn restart(State(engine): State<Arc<Engine>>, by: Option<Extension<Author>>) -> Result<StatusCode, Rejection> {
    engine.restart(by.map(|Extension(author)| author)).await?;
    Ok(StatusCode::ACCEPTED)
}

/// The admin password, typed again for a factory reset.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FactoryReset {
    #[schema(example = "otter-maple-canyon-ember-417")]
    pub password: String,
}

/// Return the appliance to first boot: its configuration, accounts, sessions, agent grants,
/// certificate, logs and statistics are erased, and the installed system version is kept. Then the
/// box powers off, ready to hand on; on its next start it is at first boot, with a new
/// certificate. It needs the admin password again. Once answered it goes on whatever happens, a
/// power cut included: every client loses the appliance at once, and nothing is answered after.
#[utoipa::path(
    post,
    path = "/system/factory-reset",
    tag = "system",
    request_body = FactoryReset,
    responses(
        (status = 202, description = "The factory reset is under way; the box powers off once it is done"),
        (status = 401, description = "That isn't the admin password, or there is none yet (`wrong_password`)", body = ApiError)
    )
)]
async fn factory_reset(
    State(engine): State<Arc<Engine>>,
    Json(reset): Json<FactoryReset>,
) -> Result<StatusCode, Rejection> {
    engine.factory_reset(&reset.password).await?;
    Ok(StatusCode::ACCEPTED)
}

/// Read whether the recovery is open to the device asking: the router booted less than 10 minutes
/// ago, and for a minute at least it has heard this device on one of its ports and nothing else.
/// While it is, signing in on this device moves it into Home, and it may factory reset the router
/// without the admin password. It answers before sign-in, since a device that lost its session, or
/// whose owner forgot the password, asks it from the sign-in page.
#[utoipa::path(get, path = "/system/recovery", tag = "system", responses((status = 200, body = Recovery)))]
async fn get_recovery(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
) -> Result<Json<Recovery>, Rejection> {
    let open = engine.recovery_open(caller.device.as_ref()).await?;
    Ok(Json(Recovery { status: RecoveryStatus { open } }))
}

/// The last resort, for an owner who forgot the admin password: a factory reset without it, from the
/// one device alone with the router soon after it started (see `GET /system/recovery`). It erases
/// what a factory reset with the password erases, and the box powers off once it is done. It
/// answers before sign-in.
#[utoipa::path(
    post,
    path = "/system/recovery/factory-reset",
    tag = "system",
    responses(
        (status = 202, description = "The factory reset is under way; the box powers off once it is done"),
        (status = 422, description = "The recovery isn't open to this device (`not_alone`)", body = ApiError)
    )
)]
async fn factory_reset_alone(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
) -> Result<StatusCode, Rejection> {
    engine.factory_reset_alone(caller.device.as_ref()).await?;
    Ok(StatusCode::ACCEPTED)
}

/// The admin password, typed again for the configuration file, which is encrypted with it.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Download {
    #[schema(example = "otter-maple-canyon-ember-417")]
    pub password: String,
}

/// The configuration file: an age file, encrypted with a password.
#[derive(utoipa::ToSchema)]
#[schema(value_type = String, format = Binary)]
#[allow(dead_code)]
pub struct ConfigurationFile(Vec<u8>);

/// Download the configuration file: everything the router keeps (its configuration, accounts,
/// sessions, History, the devices it has seen) and its certificate with the private key, so a restore
/// brings it back exactly. It is encrypted with the admin password, which it needs again, in the
/// age format: `age -d` opens it too, as a tar. Its name says the day, as
/// `wrenway-configuration-2030-01-07.age`. It changes nothing.
#[utoipa::path(
    post,
    path = "/system/configuration",
    tag = "system",
    request_body = Download,
    responses(
        (status = 200, description = "The configuration file, as an attachment", content_type = "application/octet-stream", body = ConfigurationFile),
        (status = 401, description = "That isn't the admin password, or there is none yet (`wrong_password`)", body = ApiError)
    )
)]
async fn download(State(engine): State<Arc<Engine>>, Json(download): Json<Download>) -> Result<Response, Rejection> {
    let (name, file) = engine.configuration(&download.password).await?;
    let disposition = format!("attachment; filename=\"{name}\"");
    Ok((
        [(header::CONTENT_TYPE, "application/octet-stream".to_owned()), (header::CONTENT_DISPOSITION, disposition)],
        file,
    )
        .into_response())
}

/// A configuration file to restore, and the password that opens it, as a form.
#[derive(utoipa::ToSchema)]
#[allow(dead_code)]
pub struct Restore {
    /// The configuration file, as downloaded.
    #[schema(value_type = String, format = Binary)]
    file: Vec<u8>,
    /// Before the admin password is saved, the file's password. Once it is, the admin password,
    /// which opens the file too unless it was downloaded with another.
    #[schema(example = "otter-maple-canyon-ember-417")]
    password: String,
    /// The password the file was downloaded with, only when the admin password doesn't open it.
    file_password: Option<String>,
    /// `true` to restore a file made on another box all the same, once a restore said so (409
    /// `another_box`).
    another_box: Option<bool>,
}

/// A configuration file to restore without signing in, and its password, as a form.
#[derive(utoipa::ToSchema)]
#[allow(dead_code)]
pub struct RestoreAlone {
    /// The configuration file, as downloaded.
    #[schema(value_type = String, format = Binary)]
    file: Vec<u8>,
    /// The password the file was downloaded with.
    #[schema(example = "otter-maple-canyon-ember-417")]
    password: String,
    /// `true` to restore a file made on another box all the same, once a restore said so (409
    /// `another_box`).
    another_box: Option<bool>,
}

/// The fields of a restore's form: the file, and the passwords.
struct Form {
    file: Vec<u8>,
    password: String,
    file_password: Option<String>,
    another_box: bool,
}

impl Form {
    async fn read(multipart: Result<Multipart, MultipartRejection>) -> Result<Form, Rejection> {
        let invalid = |message: String| Rejection::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_request", message);
        let mut multipart = multipart.map_err(|e| invalid(e.body_text()))?;
        let (mut file, mut password, mut file_password, mut another_box) = (None, None, None, false);
        while let Some(field) = multipart.next_field().await.map_err(|e| invalid(e.body_text()))? {
            match field.name() {
                Some("file") => file = Some(field.bytes().await.map_err(|e| invalid(e.body_text()))?.to_vec()),
                Some("password") => password = Some(field.text().await.map_err(|e| invalid(e.body_text()))?),
                Some("file_password") => file_password = Some(field.text().await.map_err(|e| invalid(e.body_text()))?),
                Some("another_box") => another_box = field.text().await.map_err(|e| invalid(e.body_text()))? == "true",
                Some(other) => return Err(invalid(format!("There is no field {other:?} in a restore."))),
                None => return Err(invalid("A field of a restore has no name.".into())),
            }
        }
        let file = file.ok_or_else(|| invalid("A restore needs its file, in the field `file`.".into()))?;
        let password =
            password.ok_or_else(|| invalid("A restore needs a password, in the field `password`.".into()))?;
        Ok(Form { file, password, file_password: file_password.filter(|p| !p.is_empty()), another_box })
    }
}

/// Restore a configuration file: everything in it replaces everything the router keeps, its
/// certificate included, and History becomes the file's. Once answered, the core starts again on it,
/// without a reboot, so every client loses the router for a moment, and signs in again with the
/// password the file was downloaded with. Then the restore is a risky change: History gets "Restored a
/// configuration", pending in the confirm window, and unless a client confirms it within 90 seconds
/// the router goes back to what it had before the restore, files and all. A file made on another box
/// is refused with 409 `another_box` until it is sent again with `another_box`. Before the admin
/// password is saved anyone may restore, with the file's password; once it is, the caller is signed
/// in and sends the admin password, and the file's own password too, only when the admin password
/// doesn't open the file.
#[utoipa::path(
    post,
    path = "/system/restore",
    tag = "system",
    request_body(content = Restore, content_type = "multipart/form-data"),
    responses(
        (status = 202, description = "The core starts again on the restored configuration"),
        (status = 401, description = "That isn't the admin password (`wrong_password`), or the file's (`wrong_file_password`; before the admin password is saved, `wrong_password`)", body = ApiError),
        (status = 409, description = "The file was made on another box: ports and devices may not match (`another_box`). Send it again with `another_box` set to restore it all the same", body = ApiError),
        (status = 422, description = "The admin password doesn't open the file, and no `file_password` was sent (`file_password_needed`); it isn't a whole configuration file (`not_a_configuration`); or it was made by a newer version of Wrenway (`too_new`)", body = ApiError)
    )
)]
async fn restore(
    State(engine): State<Arc<Engine>>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<StatusCode, Rejection> {
    let form = Form::read(multipart).await?;
    engine.restore(form.file, &form.password, form.file_password.as_deref(), form.another_box).await?;
    Ok(StatusCode::ACCEPTED)
}

/// Restore a configuration file without signing in, with the password it was downloaded with, from
/// the one device alone with the router soon after it started (see `GET /system/recovery`): the way
/// back for an owner who forgot the router's password. Otherwise as `POST /system/restore`. It
/// answers before sign-in.
#[utoipa::path(
    post,
    path = "/system/recovery/restore",
    tag = "system",
    request_body(content = RestoreAlone, content_type = "multipart/form-data"),
    responses(
        (status = 202, description = "The core starts again on the restored configuration"),
        (status = 401, description = "That isn't the file's password (`wrong_password`)", body = ApiError),
        (status = 409, description = "The file was made on another box (`another_box`), as `POST /system/restore` says", body = ApiError),
        (status = 422, description = "The recovery isn't open to this device (`not_alone`), it isn't a whole configuration file (`not_a_configuration`), or it was made by a newer version of Wrenway (`too_new`)", body = ApiError)
    )
)]
async fn restore_alone(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<StatusCode, Rejection> {
    let form = Form::read(multipart).await?;
    engine.restore_alone(caller.device.as_ref(), form.file, &form.password, form.another_box).await?;
    Ok(StatusCode::ACCEPTED)
}

/// Which disk to install onto, the admin password, and a configuration file to bring, as a form.
#[derive(utoipa::ToSchema)]
#[allow(dead_code)]
pub struct Install {
    /// The disk to erase and install onto: the `id` of one of `GET /system`'s `disks`.
    #[schema(example = "nvme0n1")]
    disk: String,
    /// Once the admin password is saved, the admin password, typed again. Before it is, nothing, or
    /// the password of the `file` brought.
    #[schema(example = "otter-maple-canyon-ember-417")]
    password: Option<String>,
    /// A configuration file, as downloaded, for the installed router to start from, in place of what
    /// the router has now.
    #[schema(value_type = Option<String>, format = Binary)]
    file: Option<Vec<u8>>,
    /// The password the `file` was downloaded with, only when the admin password doesn't open it.
    file_password: Option<String>,
    /// `true` to install a `file` made on another box all the same, once an install said so (409
    /// `another_box`).
    another_box: Option<bool>,
}

/// Install the router onto the box's disk, from the USB stick it runs live from, carrying everything
/// it has now: the setup, accounts, sessions, History and certificate, so the installed router
/// starts as this one, and a browser simply reconnects. Should the wizard be at its first page, the
/// welcome, the installed router goes on at the check. With a configuration `file`, the installed
/// router starts from the file instead, as a restore would bring it back, with nothing to confirm;
/// the file opens as `POST /system/restore` opens it. The disk is erased whole first. It is a job: it
/// answers at once, and the install runs on through its phases (`erasing`, `copying`, `finishing`,
/// then `remove_stick`): follow it on the `jobs` topic. Once it says to remove the stick, the box
/// restarts from its disk as soon as the stick is pulled. An install that fails says so in its job,
/// and the router goes on running from the stick. Once the admin password exists, the caller is
/// signed in and sends it again; before, anyone may install, with the file's password when bringing
/// one.
#[utoipa::path(
    post,
    path = "/system/install",
    tag = "system",
    request_body(content = Install, content_type = "multipart/form-data"),
    responses(
        (status = 202, description = "The install, running", body = Job),
        (status = 401, description = "That isn't the admin password (`wrong_password`), or the file's (`wrong_file_password`; before the admin password is saved, `wrong_password`)", body = ApiError),
        (status = 409, description = "The router doesn't run from the USB stick (`not_live`), an install runs already (`installing`), or the file was made on another box (`another_box`)", body = ApiError),
        (status = 422, description = "No such disk is offered (`no_such_disk`), the appliance can't reach its hardware right now (`no_hal`), or the file doesn't open as `POST /system/restore` says (`file_password_needed`, `not_a_configuration`, `too_new`)", body = ApiError)
    )
)]
async fn install(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<(StatusCode, Json<Job>), Rejection> {
    let invalid = |message: String| Rejection::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_request", message);
    let mut multipart = multipart.map_err(|e| invalid(e.body_text()))?;
    let (mut disk, mut password, mut file, mut file_password, mut another_box) =
        (None, String::new(), None, None, false);
    while let Some(field) = multipart.next_field().await.map_err(|e| invalid(e.body_text()))? {
        match field.name() {
            Some("disk") => disk = Some(field.text().await.map_err(|e| invalid(e.body_text()))?),
            Some("password") => password = field.text().await.map_err(|e| invalid(e.body_text()))?,
            Some("file") => file = Some(field.bytes().await.map_err(|e| invalid(e.body_text()))?.to_vec()),
            Some("file_password") => file_password = Some(field.text().await.map_err(|e| invalid(e.body_text()))?),
            Some("another_box") => another_box = field.text().await.map_err(|e| invalid(e.body_text()))? == "true",
            Some(other) => return Err(invalid(format!("There is no field {other:?} in an install."))),
            None => return Err(invalid("A field of an install has no name.".into())),
        }
    }
    let disk = disk.ok_or_else(|| invalid("An install needs its disk, in the field `disk`.".into()))?;
    let brought =
        file.map(|file| Brought { file, file_password: file_password.filter(|p| !p.is_empty()), another_box });
    let job = engine.install(&disk, &password, brought, by.map(|Extension(author)| author)).await?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}
