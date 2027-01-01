//! `/api/v1/system`: the appliance itself: the version it runs, its upgrades from a USB stick or to a
//! release online, and going back ([`crate::engine::Engine::upgrade`]), whether it runs live
//! from the install stick and installing it onto the box's disk then, restarting it or returning it to
//! first boot (a factory reset), downloading its configuration file and restoring one
//! ([`crate::configuration`]), and the recovery, which a device alone with the box soon after it
//! booted may use to regain access ([`crate::recovery`]), with a factory reset or a restore; and whether
//! a request came to the router's old address, the address the box holds in another DHCP server's range (#320).

use std::sync::Arc;

use axum::{
    Extension,
    body::Body,
    extract::{
        DefaultBodyLimit, Multipart, Request, State,
        multipart::{Field, MultipartRejection},
    },
    http::{StatusCode, header},
    middleware::from_fn,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use utoipa_axum::{
    router::{OpenApiRouter, UtoipaMethodRouterExt},
    routes,
};

use super::{
    caller::{Caller, arrived_at},
    error::{ApiError, Json, Rejection},
    sign_ins::takes_the_password,
};
use crate::{
    engine::{Brought, Engine, Restored, no_room_for_a_file},
    resources::{
        Author, ConfirmWindow, Firmware, Job, OldAddress, OldAddressStatus, Recovery, RecoveryStatus, System, TimeZone,
    },
    state::{FirmwareSpecPatch, TimeZoneSpecPatch},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new()
        .routes(routes!(get_system))
        .routes(routes!(restart))
        .routes(routes!(get_firmware, update_firmware))
        .routes(routes!(check_firmware))
        .routes(routes!(get_time_zone, update_time_zone))
        .routes(routes!(upgrade, cancel_upgrade))
        .routes(routes!(go_back))
        .routes(routes!(factory_reset).layer(from_fn(takes_the_password)))
        .routes(routes!(get_recovery))
        .routes(routes!(get_old_address))
        .routes(routes!(factory_reset_alone))
        .routes(routes!(download).layer(from_fn(takes_the_password)))
        // A password that must wait is refused before it waits for another upload.
        .merge(
            uploads(OpenApiRouter::new().routes(routes!(install)).routes(routes!(restore)))
                .layer(from_fn(takes_the_password)),
        )
        .merge(uploads(OpenApiRouter::new().routes(routes!(restore_alone))))
}

/// The routes that take a configuration file.
fn uploads(routes: OpenApiRouter<Arc<Engine>>) -> OpenApiRouter<Arc<Engine>> {
    routes.layer(DefaultBodyLimit::disable()).layer(from_fn(one_upload_at_a_time))
}

/// The most bytes a field of a form takes, but for its file: far more than a password.
const MOST_TEXT: usize = 4096;

/// Lets one upload (a restore's or an install's form) be read at a time; any other waits its turn,
/// its bytes left unread. Each is read whole onto the disk, up to what [`Engine::upload`] says, so without
/// this a few sent at once could fill it, the recovery's restore, which answers before sign-in, among them. They are rare, and each is over in seconds, so waiting costs nobody.
async fn one_upload_at_a_time(request: axum::extract::Request, next: axum::middleware::Next) -> Response {
    static UPLOADS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let _turn = UPLOADS.acquire().await.expect("the semaphore is never closed");
    next.run(request).await
}

/// Read what the appliance knows about itself: the version it runs, and whether the box runs live,
/// from the install stick. Whether an update exists is not known yet; it needs signed release
/// metadata, which comes later. `GET /system/firmware` says what the USB sticks hold.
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

/// Read the box's system version and its upgrades: which releases it follows and whether it updates
/// itself, the version it runs and whether it is on trial, what its other slot holds (the previous
/// version, one that failed its trial, or one the owner went back from), the newest release as it last
/// heard, the upgrade files on the USB sticks plugged in now, each taken or with why not, and
/// the upgrade running, as its job. The HAL doesn't say when a stick comes or goes: a page asks again
/// every few seconds.
#[utoipa::path(
    get,
    path = "/system/firmware",
    tag = "system",
    responses(
        (status = 200, body = Firmware),
        (status = 422, description = "The appliance can't reach its hardware right now (`no_hal`)", body = ApiError)
    )
)]
async fn get_firmware(State(engine): State<Arc<Engine>>) -> Result<Json<Firmware>, Rejection> {
    Ok(Json(engine.firmware().await?))
}

/// A change to what the router updates to: the fields of its `spec` to change. Fields left out stay as
/// they are.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FirmwareUpdate {
    pub spec: FirmwareSpecPatch,
}

/// Change which releases the router follows (`ring`), whether it and its plugins update by themselves
/// (`automatic`), and from what time of day (`time`). The router never goes to an older version by itself: following releases that
/// are behind the version running, it waits for a newer one. From Activate on it is a revision. Only the
/// root account may.
#[utoipa::path(
    patch,
    path = "/system/firmware",
    tag = "system",
    request_body = FirmwareUpdate,
    responses(
        (status = 200, description = "The box's version and its upgrades, as `GET` answers them", body = Firmware),
        (status = 401, description = "Nobody is signed in (`not_signed_in`)", body = ApiError),
        (status = 403, description = "Only the root account may (`root_only`)", body = ApiError),
        (status = 422, description = "The appliance can't reach its hardware right now (`no_hal`)", body = ApiError)
    )
)]
async fn update_firmware(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Json(update): Json<FirmwareUpdate>,
) -> Result<Json<Firmware>, Rejection> {
    Ok(Json(engine.update_firmware(&update.spec, by.map(|Extension(author)| author)).await?))
}

/// Read the time zone the appliance tells the time of day in, and those there are to choose from. It is
/// the browser's that saved the admin password, until the root account chooses another; null when none is
/// known, and the appliance then tells the time in UTC.
#[utoipa::path(
    get,
    path = "/system/time-zone",
    tag = "system",
    responses((status = 200, body = TimeZone))
)]
async fn get_time_zone(State(engine): State<Arc<Engine>>) -> Result<Json<TimeZone>, Rejection> {
    Ok(Json(engine.time_zone()?))
}

/// A change to the time zone.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TimeZoneUpdate {
    pub spec: TimeZoneSpecPatch,
}

/// Change the time zone the appliance tells the time of day in: schedules, usage and automatic updates
/// follow it from now on. From Activate on it is a revision. Only the root account may.
#[utoipa::path(
    patch,
    path = "/system/time-zone",
    tag = "system",
    request_body = TimeZoneUpdate,
    responses(
        (status = 200, description = "The time zone, as `GET` answers it", body = TimeZone),
        (status = 401, description = "Nobody is signed in (`not_signed_in`)", body = ApiError),
        (status = 403, description = "Only the root account may (`root_only`)", body = ApiError),
        (status = 422, description = "The appliance knows no such time zone (`unknown_time_zone`)", body = ApiError)
    )
)]
async fn update_time_zone(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Json(update): Json<TimeZoneUpdate>,
) -> Result<Json<TimeZone>, Rejection> {
    Ok(Json(engine.update_time_zone(&update.spec, by.map(|Extension(author)| author)).await?))
}

/// Look for a new release now, as the web UI does when Settings opens. It answers once the router has the
/// list of releases or couldn't get it, or after 5 seconds, as `GET /system/firmware` does: `releases`
/// says which it was. A list a minute old isn't fetched again.
#[utoipa::path(
    post,
    path = "/system/firmware/check",
    tag = "system",
    responses(
        (status = 200, body = Firmware),
        (status = 422, description = "The appliance can't reach its hardware right now (`no_hal`)", body = ApiError)
    )
)]
async fn check_firmware(State(engine): State<Arc<Engine>>) -> Result<Json<Firmware>, Rejection> {
    Ok(Json(engine.check_firmware().await?))
}

/// Which upgrade file to upgrade from.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Upgrade {
    /// The `id` of one of `GET /system/firmware`'s `files`, or of `releases.newest`.
    #[schema(example = "1")]
    pub file: String,
}

/// Upgrade the box, from an upgrade file on a USB stick or to the newest release, whose file it fetches
/// first: it writes the version into its other slot, checking it as it writes, then restarts into it on trial, keeping it once the trial passes
/// and falling back to the version it runs now otherwise. It is a job (`kind: upgrade`, `version`
/// the file's): it answers once fetching or writing has started, and `progress` counts the percent, of
/// 100, on the `jobs` topic. At 100 the job is done and the box restarts: every client loses the
/// appliance until it is back. A failure fails the job, and the box runs on as it was. Only the root
/// account may. It is no revision.
#[utoipa::path(
    post,
    path = "/system/firmware/upgrade",
    tag = "system",
    request_body = Upgrade,
    responses(
        (status = 202, description = "The upgrade, running", body = Job),
        (status = 401, description = "Nobody is signed in (`not_signed_in`)", body = ApiError),
        (status = 403, description = "Only the root account may upgrade (`root_only`)", body = ApiError),
        (status = 409, description = "The box takes no upgrade files (`not_upgradeable`), the version running is on trial (`on_trial`), or an upgrade runs already (`upgrading`)", body = ApiError),
        (status = 422, description = "No stick holds that file, or it isn't the newest release any more (`no_such_file`), the box doesn't take it (`file_refused`), the HAL said no otherwise (`hal_failed`), or the appliance can't reach its hardware right now (`no_hal`)", body = ApiError)
    )
)]
async fn upgrade(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Json(request): Json<Upgrade>,
) -> Result<(StatusCode, Json<Job>), Rejection> {
    let job = engine.upgrade(&request.file, by.map(|Extension(author)| author)).await?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}

/// Cancel the upgrade being fetched or written: the router stops soon after, and its job ends
/// `cancelled`; the box runs on as it was, the other slot empty. Once the new version is written
/// whole the box restarts into it, and it is too late. Only the root account may.
#[utoipa::path(
    delete,
    path = "/system/firmware/upgrade",
    tag = "system",
    responses(
        (status = 202, description = "The upgrade stops: its job ends `cancelled`"),
        (status = 401, description = "Nobody is signed in (`not_signed_in`)", body = ApiError),
        (status = 403, description = "Only the root account may cancel an upgrade (`root_only`)", body = ApiError),
        (status = 409, description = "No upgrade is being written (`not_writing`): none runs, or it is written and the box restarts into it", body = ApiError),
        (status = 422, description = "The HAL said no otherwise (`hal_failed`), or the appliance can't reach its hardware right now (`no_hal`)", body = ApiError)
    )
)]
async fn cancel_upgrade(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
) -> Result<StatusCode, Rejection> {
    engine.cancel_upgrade(by.map(|Extension(author)| author)).await?;
    Ok(StatusCode::ACCEPTED)
}

/// Go back to the version the box ran before, with its configuration as it was then: changes made
/// since are lost. The box restarts into it on trial, as after an upgrade. While the version running
/// is on trial, it is a restart, which falls back. It answers once the box has started going down:
/// every client then loses the appliance until it is back. Only the root account may. It is no
/// revision.
#[utoipa::path(
    post,
    path = "/system/firmware/back",
    tag = "system",
    responses(
        (status = 202, description = "The box is going back"),
        (status = 401, description = "Nobody is signed in (`not_signed_in`)", body = ApiError),
        (status = 403, description = "Only the root account may go back (`root_only`)", body = ApiError),
        (status = 409, description = "There is no previous version (`no_previous`), or an upgrade runs (`upgrading`)", body = ApiError),
        (status = 422, description = "The HAL said no otherwise (`hal_failed`), or the appliance can't reach its hardware right now (`no_hal`)", body = ApiError)
    )
)]
async fn go_back(State(engine): State<Arc<Engine>>, by: Option<Extension<Author>>) -> Result<StatusCode, Rejection> {
    engine.go_back(by.map(|Extension(author)| author)).await?;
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
        (status = 401, description = "That isn't the admin password, or there is none yet (`wrong_password`)", body = ApiError),
        (status = 429, description = "Too many wrong passwords came from this address (`too_many_passwords`)", body = ApiError)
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

/// Read whether this request came to the router's old address (#320): the address it
/// holds in another DHCP server's range, once that server is silenced, and how long that address
/// lasts. A browser there is on a device still in the old range, which reconnecting moves into the
/// router's own; the web UI says so on every page, counting down. It goes by the address the request
/// reached, whatever name it came by. It answers before sign-in, since such a browser may have no
/// session yet.
#[utoipa::path(get, path = "/system/old-address", tag = "system", responses((status = 200, body = OldAddress)))]
async fn get_old_address(State(engine): State<Arc<Engine>>, request: Request) -> Result<Json<OldAddress>, Rejection> {
    let (parts, _) = request.into_parts();
    let left = engine.old_address_stops_in(&arrived_at(&parts)).await?;
    let stops_in_seconds = left.map(|left| left.as_secs().max(0) as u64);
    Ok(Json(OldAddress { status: OldAddressStatus { stops_in_seconds } }))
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
    /// `true` for everything: the traffic history, the sites, the floor plans and what the plugins keep,
    /// such as their sign-ins, too.
    #[serde(default)]
    #[schema(default = false)]
    pub everything: bool,
}

/// The configuration file: an age file, encrypted with a password.
#[derive(utoipa::ToSchema)]
#[schema(value_type = String, format = Binary)]
#[allow(dead_code)]
pub struct ConfigurationFile(Vec<u8>);

/// Download the configuration file: everything the router keeps (its configuration, accounts,
/// sessions, History, the devices it has seen), so a restore brings it back. Not the certificate or
/// its private key: they belong to the box, which keeps them through a restore. It is encrypted with
/// the admin password, which it needs again, in the age format: `age -d` opens it too, as a tar. Its
/// name says the day, as `wrenway-configuration-2030-01-07.age`. It changes nothing.
///
/// With `everything` it holds the traffic history, the sites, the floor plans and what the plugins keep
/// too, as `wrenway-everything-2030-01-07.age`: a router restored from it signs in to the plugins' services
/// as this one.
#[utoipa::path(
    post,
    path = "/system/configuration",
    tag = "system",
    request_body = Download,
    responses(
        (status = 200, description = "The configuration file, as an attachment", content_type = "application/octet-stream", body = ConfigurationFile),
        (status = 401, description = "That isn't the admin password, or there is none yet (`wrong_password`)", body = ApiError),
        (status = 409, description = "What a plugin keeps couldn't be saved just now (`plugin_not_saved`)", body = ApiError),
        (status = 422, description = "The router's disk has no room to make the file (`no_room`), or its plugins can't be saved while it can't reach its hardware (`no_hal`)", body = ApiError),
        (status = 429, description = "Too many wrong passwords came from this address (`too_many_passwords`)", body = ApiError)
    )
)]
async fn download(State(engine): State<Arc<Engine>>, Json(download): Json<Download>) -> Result<Response, Rejection> {
    let (name, file) = engine.configuration(&download.password, download.everything).await?;
    let disposition = format!("attachment; filename=\"{name}\"");
    let size = file.metadata().map_err(unread)?.len();
    let headers = [
        (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
        (header::CONTENT_DISPOSITION, disposition),
        (header::CONTENT_LENGTH, size.to_string()),
    ];
    // It may be larger than the memory, so it is read as it is sent.
    let sent = futures_util::stream::try_unfold(tokio::fs::File::from_std(file), |mut file| async move {
        let mut bytes = vec![0; 64 * 1024];
        let read = file.read(&mut bytes).await?;
        bytes.truncate(read);
        Ok::<_, std::io::Error>((read > 0).then_some((bytes, file)))
    });
    Ok((headers, Body::from_stream(sent)).into_response())
}

/// A file of the router's own that can't be read or written.
fn unread(e: std::io::Error) -> Rejection {
    tracing::error!("a configuration file can't be sent or taken: {e}");
    match e.kind() {
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => no_room_for_a_file().into(),
        _ => Rejection::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", "Something went wrong in the appliance."),
    }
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
    /// `true` to restore only the settings of a file with everything.
    settings_only: Option<bool>,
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
    /// `true` to restore only the settings of a file with everything.
    settings_only: Option<bool>,
}

/// The fields of a restore's or an install's form, as sent: each form says which it needs.
#[derive(Default)]
struct Fields {
    disk: Option<String>,
    file: Option<std::fs::File>,
    password: Option<String>,
    file_password: Option<String>,
    another_box: bool,
    settings_only: bool,
}

impl Fields {
    /// The fields of `what`'s form ("a restore"), which takes a `disk` too when `takes_disk`. The file goes
    /// onto the disk as it comes.
    async fn read(
        engine: &Engine,
        multipart: Result<Multipart, MultipartRejection>,
        what: &str,
        takes_disk: bool,
    ) -> Result<Fields, Rejection> {
        let mut multipart = multipart.map_err(|e| invalid(e.body_text()))?;
        let mut fields = Fields::default();
        while let Some(field) = multipart.next_field().await.map_err(|e| invalid(e.body_text()))? {
            let name = field.name().map(str::to_owned);
            match name.as_deref() {
                Some("file") => fields.file = Some(uploaded(engine, field).await?),
                Some("disk") if takes_disk => fields.disk = Some(text(field).await?),
                Some("password") => fields.password = Some(text(field).await?),
                Some("file_password") => fields.file_password = Some(text(field).await?).filter(|p| !p.is_empty()),
                Some("another_box") => fields.another_box = text(field).await? == "true",
                Some("settings_only") => fields.settings_only = text(field).await? == "true",
                Some(other) => return Err(invalid(format!("There is no field {other:?} in {what}."))),
                None => return Err(invalid(format!("A field of {what} has no name."))),
            }
        }
        Ok(fields)
    }

    /// The file sent, if any, as the engine takes it.
    fn brought(&mut self) -> Option<Brought> {
        Some(Brought {
            file: self.file.take()?,
            file_password: self.file_password.take(),
            another_box: self.another_box,
            settings_only: self.settings_only,
        })
    }
}

/// The file in `field`, on the disk, at its start.
async fn uploaded(engine: &Engine, mut field: Field<'_>) -> Result<std::fs::File, Rejection> {
    let (file, most) = engine.upload()?;
    let mut file = tokio::fs::File::from_std(file);
    let mut size = 0;
    while let Some(bytes) = field.chunk().await.map_err(|e| invalid(e.body_text()))? {
        size += bytes.len() as u64;
        if size > most {
            return Err(no_room_for_a_file().into());
        }
        file.write_all(&bytes).await.map_err(unread)?;
    }
    file.flush().await.map_err(unread)?;
    file.rewind().await.map_err(unread)?;
    Ok(file.into_std().await)
}

/// A field's text.
async fn text(mut field: Field<'_>) -> Result<String, Rejection> {
    let mut text = Vec::new();
    while let Some(bytes) = field.chunk().await.map_err(|e| invalid(e.body_text()))? {
        text.extend_from_slice(&bytes);
        if text.len() > MOST_TEXT {
            return Err(invalid("A field is too long.".into()));
        }
    }
    String::from_utf8(text).map_err(|_| invalid("A field isn't text.".into()))
}

/// A form that can't be read, or lacks a field it needs.
fn invalid(message: String) -> Rejection {
    Rejection::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_request", message)
}

/// What a restore's form brings, and its password.
async fn restoring(
    engine: &Engine,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<(Brought, String), Rejection> {
    let mut fields = Fields::read(engine, multipart, "a restore", false).await?;
    let brought = fields.brought();
    let brought = brought.ok_or_else(|| invalid("A restore needs its file, in the field `file`.".into()))?;
    let password = fields.password;
    Ok((brought, password.ok_or_else(|| invalid("A restore needs a password, in the field `password`.".into()))?))
}

/// Restore a configuration file. On a router with History (activated), the file's configuration
/// (what a revision holds: names, groups, pauses, schedules, the WAN, the LAN, the accounts and their
/// passwords) becomes a new revision, "Restored a configuration", as a rollback does: it answers the
/// confirm window it opens or joins, and unless a client confirms it (`POST
/// /changesets/pending/confirm`) within 90 seconds, it reverts. The router keeps its own History,
/// sessions and everything it observed, and goes on serving. On a router without History yet (first
/// boot), the file's store replaces everything the router keeps, History included: once answered,
/// the core starts again on it, without a reboot, so every client loses the router for a moment, and
/// signs in again with the password the file was downloaded with. It is kept at once, with no confirm
/// window, whether the file has History or not: there is nothing to protect. Either way the router keeps its own certificate: a
/// file holds none, and one in a file made before that is ignored. A file made on another box is
/// refused with 409 `another_box` until it is sent again with `another_box`. Before the admin
/// password is saved anyone may restore, with the file's password; once it is, the caller is signed
/// in and sends the admin password, and the file's own password too, only when the admin password
/// doesn't open the file.
///
/// A file with everything brings back the traffic history, the sites, the floor plans and what the
/// plugins keep too, in place of the router's own, unless `settings_only` is set. On a router with History
/// they come in place once the change is confirmed: the core then starts again, without a reboot.
#[utoipa::path(
    post,
    path = "/system/restore",
    tag = "system",
    request_body(content = Restore, content_type = "multipart/form-data"),
    responses(
        (status = 201, description = "Restored as a new revision, pending in the confirm window it opened or joined", body = ConfirmWindow),
        (status = 202, description = "The router had no History: the core starts again on the restored configuration"),
        (status = 401, description = "Incorrect admin password (`wrong_password`), or file password (`wrong_file_password`; before the admin password is saved, `wrong_password`)", body = ApiError),
        (status = 409, description = "The file was made on another box: ports and devices may not match (`another_box`). Send it again with `another_box` set to restore it all the same. Or it has more than the settings, and another change waits to be confirmed (`change_pending`)", body = ApiError),
        (status = 422, description = "The admin password doesn't open the file, and no `file_password` was sent (`file_password_needed`); it isn't a whole configuration file (`not_a_configuration`); it was made by a newer version of Wrenway (`too_new`); opening it takes more memory than the box has to spare (`too_heavy`), or more room than its disk has (`no_room`); or the appliance can't reach its hardware right now (`no_hal`)", body = ApiError),
        (status = 429, description = "Too many wrong passwords came from this address (`too_many_passwords`)", body = ApiError)
    )
)]
async fn restore(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    by: Option<Extension<Author>>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<Response, Rejection> {
    let (brought, password) = restoring(&engine, multipart).await?;
    let by = by.map(|Extension(author)| author);
    Ok(answered(engine.restore(brought, &password, by, caller.device.as_ref()).await?))
}

/// What a restore answers: the confirm window of its revision, or that the core starts again.
fn answered(restored: Restored) -> Response {
    match restored {
        Restored::InHistory(window) => (StatusCode::CREATED, Json(window)).into_response(),
        Restored::StartsAgain => StatusCode::ACCEPTED.into_response(),
    }
}

/// Restore a configuration file without signing in, with the password it was downloaded with, from
/// the one device alone with the router soon after it started (see `GET /system/recovery`): the way
/// back for an owner who forgot the router's password. Otherwise as `POST /system/restore`: on a
/// router with History the revision is the root account's, and the device then signs in with the
/// file's password, which is the admin password now, to confirm it. It answers before sign-in.
#[utoipa::path(
    post,
    path = "/system/recovery/restore",
    tag = "system",
    request_body(content = RestoreAlone, content_type = "multipart/form-data"),
    responses(
        (status = 201, description = "Restored as a new revision, pending in the confirm window it opened or joined", body = ConfirmWindow),
        (status = 202, description = "The router had no History: the core starts again on the restored configuration"),
        (status = 401, description = "Incorrect file password (`wrong_password`)", body = ApiError),
        (status = 409, description = "The file was made on another box (`another_box`), as `POST /system/restore` says", body = ApiError),
        (status = 422, description = "The recovery isn't open to this device (`not_alone`), it isn't a whole configuration file (`not_a_configuration`), it was made by a newer version of Wrenway (`too_new`), opening it takes more memory than the box has to spare (`too_heavy`) or more room than its disk has (`no_room`), or the appliance can't reach its hardware right now (`no_hal`)", body = ApiError)
    )
)]
async fn restore_alone(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<Response, Rejection> {
    // Before the file is read: it answers before sign-in, so anyone may send one.
    engine.admit_restore_alone(caller.device.as_ref()).await?;
    let (brought, password) = restoring(&engine, multipart).await?;
    Ok(answered(engine.restore_alone(caller.device.as_ref(), brought, &password).await?))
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
    /// `true` to bring only the settings of a `file` with everything.
    settings_only: Option<bool>,
}

/// Install the router onto the box's disk, from the USB stick it runs live from, carrying everything
/// it has now: the setup, accounts, sessions, History, traffic history, floor plans and certificate, so the installed router
/// starts as this one, and a browser simply reconnects. Should the wizard be at its first page, the
/// welcome, the installed router goes on at the check. With a configuration `file`, the installed
/// router starts from the file instead, as a restore would bring it back, with nothing to confirm,
/// and with this router's certificate, since a file holds none; the file opens as `POST
/// /system/restore` opens it. The disk is erased whole first. It is a job: it answers at once, and
/// the install runs on through its phases (`erasing`, `copying`, `finishing`, then `remove_stick`):
/// follow it on the `jobs` topic. Once it says to remove the stick, the box restarts from its disk as
/// soon as the stick is pulled. An install that fails says so in its job, and the router goes on
/// running from the stick. Once the admin password exists, the caller is signed in and sends it
/// again; before, anyone may install, with the file's password when bringing one.
#[utoipa::path(
    post,
    path = "/system/install",
    tag = "system",
    request_body(content = Install, content_type = "multipart/form-data"),
    responses(
        (status = 202, description = "The install, running", body = Job),
        (status = 401, description = "That isn't the admin password (`wrong_password`), or the file's (`wrong_file_password`; before the admin password is saved, `wrong_password`)", body = ApiError),
        (status = 409, description = "The router doesn't run from the USB stick (`not_live`), an install runs already (`installing`), or the file was made on another box (`another_box`)", body = ApiError),
        (status = 422, description = "No such disk is offered (`no_such_disk`), the appliance can't reach its hardware right now (`no_hal`), or the file doesn't open as `POST /system/restore` says (`file_password_needed`, `not_a_configuration`, `too_new`, `too_heavy`, `no_room`)", body = ApiError),
        (status = 429, description = "Too many wrong passwords came from this address (`too_many_passwords`)", body = ApiError)
    )
)]
async fn install(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<(StatusCode, Json<Job>), Rejection> {
    let mut fields = Fields::read(&engine, multipart, "an install", true).await?;
    let brought = fields.brought();
    let disk = fields.disk.ok_or_else(|| invalid("An install needs its disk, in the field `disk`.".into()))?;
    let password = fields.password.unwrap_or_default();
    let job = engine.install(&disk, &password, brought, by.map(|Extension(author)| author)).await?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}
