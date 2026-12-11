// SPDX-License-Identifier: GPL-3.0-or-later
//! HTTP API routes.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::battery::{Battery, BatteryStatus};
use crate::devices::{Devices, HostDev, HostDevices};
use crate::engine::{Engine, EngineStatus};
use crate::error::{ApiError, ApiResult};
use crate::host::{self, CpuSampler};
use crate::libvirt::{Action, CreateVm, HostInfo, Libvirt, Media, UpdateResources, VmDetail, VmState, VmSummary};
use crate::media::{CatalogEntry, DownloadRequest, MediaManager, Transfer, UsbIso, CATALOG};
use crate::network::{ConnectRequest, Network, NetworkStatus, WifiNetwork};
use crate::performance::Performance;
use crate::resources::ResourcePolicy;
use crate::sessions::{SessionManager, SessionsView, UpdatePrefs};
use crate::system::{Disk, InstallRequest, InstallState, PowerAction, System, SystemInfo};

/// Shared application state.
pub struct AppState {
    pub libvirt: Libvirt,
    pub sessions: SessionManager,
    pub system: System,
    pub network: Network,
    pub battery: Battery,
    pub engine: Engine,
    pub performance: Performance,
    pub media: MediaManager,
    pub devices: Devices,
    pub cpu: CpuSampler,
}

pub type Shared = Arc<AppState>;

/// Runs a blocking libvirt call off the async runtime.
async fn blocking<T, F>(state: &Shared, f: F) -> ApiResult<T>
where
    T: Send + 'static,
    F: FnOnce(&AppState) -> ApiResult<T> + Send + 'static,
{
    let s = state.clone();
    tokio::task::spawn_blocking(move || f(&s)).await?
}

#[derive(Serialize)]
struct HostStatus {
    #[serde(flatten)]
    info: HostInfo,
    cpu_usage: f64,
    memory_total_kib: u64,
    memory_available_kib: u64,
}

async fn host_status(State(s): State<Shared>) -> ApiResult<Json<HostStatus>> {
    blocking(&s, |s| {
        let info = s.libvirt.host_info()?;
        let (total, avail) = host::read_memory().unwrap_or((info.memory_kib, 0));
        Ok(Json(HostStatus { cpu_usage: s.cpu.sample(), memory_total_kib: total, memory_available_kib: avail, info }))
    })
    .await
}

async fn list_vms(State(s): State<Shared>) -> ApiResult<Json<Vec<VmSummary>>> {
    blocking(&s, |s| s.libvirt.list_vms().map(Json)).await
}

async fn get_vm(State(s): State<Shared>, Path(uuid): Path<String>) -> ApiResult<Json<VmDetail>> {
    blocking(&s, move |s| s.libvirt.vm(&uuid).map(Json)).await
}

async fn get_resources(State(s): State<Shared>, Path(uuid): Path<String>) -> ApiResult<Json<ResourcePolicy>> {
    blocking(&s, move |s| s.libvirt.policy(&uuid).map(Json)).await
}

async fn put_resources(
    State(s): State<Shared>,
    Path(uuid): Path<String>,
    Json(policy): Json<ResourcePolicy>,
) -> ApiResult<Json<ResourcePolicy>> {
    let p = blocking(&s, move |s| {
        let before = s.libvirt.policy(&uuid)?;
        if before.hide_vm != policy.hide_vm {
            // In performance mode the definition is temporary (restored on stop).
            if s.performance.active().is_some_and(|r| r.uuid == uuid) {
                return Err(ApiError::Conflict(
                    "la VM está en modo rendimiento: cambia «Ocultar que es una VM» cuando se apague".into(),
                ));
            }
        }
        s.libvirt.set_policy(&uuid, &policy)?;
        if before.hide_vm != policy.hide_vm {
            s.libvirt.set_hidden(&uuid, policy.hide_vm)?;
        }
        Ok(policy)
    })
    .await?;
    s.engine.kick();
    Ok(Json(p))
}

async fn host_devices(State(s): State<Shared>) -> ApiResult<Json<HostDevices>> {
    blocking(&s, |s| {
        let assigned = s.libvirt.assigned_devices()?;
        Ok(Json(s.devices.list(&assigned)))
    })
    .await
}

#[derive(Deserialize)]
struct AttachRequest {
    #[serde(flatten)]
    device: HostDev,
    #[serde(default)]
    force: bool,
}

#[derive(Serialize)]
struct AttachResponse {
    vm: VmDetail,
    warnings: Vec<String>,
}

async fn attach_device(
    State(s): State<Shared>,
    Path(uuid): Path<String>,
    Json(req): Json<AttachRequest>,
) -> ApiResult<Json<AttachResponse>> {
    blocking(&s, move |s| {
        s.libvirt
            .attach_hostdev(&uuid, req.device, req.force, &s.devices)
            .map(|(vm, warnings)| Json(AttachResponse { vm, warnings }))
    })
    .await
}

async fn detach_device(
    State(s): State<Shared>,
    Path(uuid): Path<String>,
    Json(dev): Json<HostDev>,
) -> ApiResult<Json<VmDetail>> {
    blocking(&s, move |s| s.libvirt.detach_hostdev(&uuid, dev).map(Json)).await
}

async fn media_catalog() -> Json<&'static [CatalogEntry]> {
    Json(CATALOG)
}

async fn media_downloads(State(s): State<Shared>) -> Json<Vec<Transfer>> {
    Json(s.media.transfers())
}

async fn media_download(State(s): State<Shared>, Json(req): Json<DownloadRequest>) -> ApiResult<Json<Transfer>> {
    s.media.download(req).map(Json)
}

async fn media_cancel(State(s): State<Shared>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    s.media.cancel(&id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn media_clear(State(s): State<Shared>) -> StatusCode {
    s.media.clear();
    StatusCode::NO_CONTENT
}

async fn media_usb() -> ApiResult<Json<Vec<UsbIso>>> {
    Ok(Json(tokio::task::spawn_blocking(crate::media::usb_isos).await?))
}

#[derive(Deserialize)]
struct PathRequest {
    path: String,
}

async fn media_usb_import(State(s): State<Shared>, Json(req): Json<PathRequest>) -> ApiResult<Json<Transfer>> {
    let usb = tokio::task::spawn_blocking(crate::media::usb_isos).await?;
    s.media.import(&req.path, &usb).map(Json)
}

async fn media_usb_eject() -> ApiResult<StatusCode> {
    tokio::task::spawn_blocking(crate::media::usb_eject).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn media_delete(State(s): State<Shared>, Json(req): Json<PathRequest>) -> ApiResult<StatusCode> {
    blocking(&s, move |s| {
        let in_use = s.libvirt.isos_in_use()?;
        s.media.delete(&req.path, &in_use)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn displays() -> Json<Vec<crate::displays::Display>> {
    Json(crate::displays::list())
}

async fn resources_status(State(s): State<Shared>) -> Json<EngineStatus> {
    Json(s.engine.status(s.performance.active()))
}

async fn create_vm(State(s): State<Shared>, Json(mut req): Json<CreateVm>) -> ApiResult<(StatusCode, Json<VmDetail>)> {
    // While a VM is in performance mode it owns the machine: new VMs stay off.
    if req.start && s.performance.active().is_some() {
        req.start = false;
    }
    blocking(&s, move |s| s.libvirt.create_vm(req).map(|v| (StatusCode::CREATED, Json(v)))).await
}

async fn update_vm(
    State(s): State<Shared>,
    Path(uuid): Path<String>,
    Json(req): Json<UpdateResources>,
) -> ApiResult<Json<VmDetail>> {
    blocking(&s, move |s| s.libvirt.update_resources(&uuid, req).map(Json)).await
}

#[derive(Deserialize)]
struct DeleteQuery {
    #[serde(default)]
    remove_disks: bool,
}

async fn delete_vm(
    State(s): State<Shared>,
    Path(uuid): Path<String>,
    Query(q): Query<DeleteQuery>,
) -> ApiResult<StatusCode> {
    blocking(&s, move |s| s.libvirt.delete_vm(&uuid, q.remove_disks)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn vm_action(State(s): State<Shared>, Path((uuid, action)): Path<(String, String)>) -> ApiResult<StatusCode> {
    let action: Action = serde_json::from_value(serde_json::Value::String(action))
        .map_err(|_| crate::error::ApiError::NotFound("acción desconocida".into()))?;
    blocking(&s, move |s| {
        if matches!(action, Action::Start | Action::Resume) {
            s.performance.guard(&uuid)?;
            if matches!(action, Action::Start) && s.libvirt.policy(&uuid)?.performance {
                return s.performance.start(&s.libvirt, &s.devices, &uuid);
            }
        }
        s.libvirt.action(&uuid, action)
    })
    .await?;
    s.engine.kick();
    Ok(StatusCode::NO_CONTENT)
}

async fn list_media(State(s): State<Shared>) -> ApiResult<Json<Vec<Media>>> {
    blocking(&s, |s| s.libvirt.list_media().map(Json)).await
}

async fn sessions(State(s): State<Shared>) -> ApiResult<Json<SessionsView>> {
    blocking(&s, |s| s.sessions.view(&s.libvirt).map(Json)).await
}

async fn session_home(State(s): State<Shared>) -> ApiResult<Json<SessionsView>> {
    let v = blocking(&s, |s| s.sessions.home(&s.libvirt).map(Json)).await;
    s.engine.kick();
    v
}

async fn session_activate(State(s): State<Shared>, Path(uuid): Path<String>) -> ApiResult<Json<SessionsView>> {
    let v = blocking(&s, move |s| {
        s.performance.guard(&uuid)?;
        let vm = s.libvirt.vm(&uuid)?.summary;
        if vm.resources.performance && matches!(vm.state, VmState::Shutoff | VmState::Crashed) {
            s.performance.start(&s.libvirt, &s.devices, &uuid)?;
        }
        s.sessions.activate(&s.libvirt, &uuid).map(Json)
    })
    .await;
    s.engine.kick();
    v
}

async fn session_close(State(s): State<Shared>, Path(uuid): Path<String>) -> ApiResult<Json<SessionsView>> {
    blocking(&s, move |s| s.sessions.close(&s.libvirt, &uuid).map(Json)).await
}

async fn session_update(
    State(s): State<Shared>,
    Path(uuid): Path<String>,
    Json(req): Json<UpdatePrefs>,
) -> ApiResult<Json<SessionsView>> {
    blocking(&s, move |s| s.sessions.update(&s.libvirt, &uuid, req).map(Json)).await
}

#[derive(Deserialize)]
struct MediaRequest {
    iso_path: Option<String>,
}

async fn set_media(
    State(s): State<Shared>,
    Path(uuid): Path<String>,
    Json(req): Json<MediaRequest>,
) -> ApiResult<Json<VmDetail>> {
    blocking(&s, move |s| s.libvirt.set_media(&uuid, req.iso_path).map(Json)).await
}

async fn system_info(State(s): State<Shared>) -> Json<SystemInfo> {
    Json(s.system.info())
}

async fn system_disks(State(s): State<Shared>) -> ApiResult<Json<Vec<Disk>>> {
    blocking(&s, |s| Ok(Json(s.system.disks()))).await
}

async fn install_state(State(s): State<Shared>) -> Json<InstallState> {
    Json(s.system.install_state())
}

async fn install_start(State(s): State<Shared>, Json(req): Json<InstallRequest>) -> ApiResult<Json<InstallState>> {
    s.system.start_install(req).map(Json)
}

#[derive(Deserialize)]
struct PowerRequest {
    action: PowerAction,
}

async fn power(State(s): State<Shared>, Json(req): Json<PowerRequest>) -> ApiResult<StatusCode> {
    s.system.power(req.action)?;
    Ok(StatusCode::ACCEPTED)
}

async fn battery(State(s): State<Shared>) -> ApiResult<Json<BatteryStatus>> {
    blocking(&s, |s| Ok(Json(s.battery.status()))).await
}

async fn network_status(State(s): State<Shared>) -> Json<NetworkStatus> {
    Json(s.network.status().await)
}

async fn wifi_networks(State(s): State<Shared>) -> ApiResult<Json<Vec<WifiNetwork>>> {
    s.network.networks().await.map(Json)
}

async fn wifi_scan(State(s): State<Shared>) -> ApiResult<StatusCode> {
    s.network.scan().await?;
    Ok(StatusCode::ACCEPTED)
}

async fn wifi_connect(State(s): State<Shared>, Json(req): Json<ConnectRequest>) -> ApiResult<StatusCode> {
    s.network.connect(req).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn wifi_disconnect(State(s): State<Shared>) -> ApiResult<StatusCode> {
    s.network.disconnect().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ForgetRequest {
    ssid: String,
}

async fn wifi_forget(State(s): State<Shared>, Json(req): Json<ForgetRequest>) -> ApiResult<StatusCode> {
    s.network.forget(&req.ssid).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct WifiPowerRequest {
    on: bool,
}

async fn wifi_power(State(s): State<Shared>, Json(req): Json<WifiPowerRequest>) -> ApiResult<StatusCode> {
    s.network.set_powered(req.on).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn version() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "name": "makid", "version": env!("CARGO_PKG_VERSION") }))
}

pub fn router() -> Router<Shared> {
    Router::new()
        .route("/api/version", get(version))
        .route("/api/host", get(host_status))
        .route("/api/media", get(list_media))
        .route("/api/vms", get(list_vms).post(create_vm))
        .route("/api/vms/{uuid}", get(get_vm).patch(update_vm).delete(delete_vm))
        .route("/api/vms/{uuid}/actions/{action}", post(vm_action))
        .route("/api/vms/{uuid}/console", get(crate::console::vnc_ws))
        .route("/api/vms/{uuid}/media", post(set_media))
        .route("/api/system", get(system_info))
        .route("/api/system/disks", get(system_disks))
        .route("/api/system/install", get(install_state).post(install_start))
        .route("/api/system/power", post(power))
        .route("/api/system/battery", get(battery))
        .route("/api/network", get(network_status))
        .route("/api/network/wifi/networks", get(wifi_networks))
        .route("/api/network/wifi/scan", post(wifi_scan))
        .route("/api/network/wifi/connect", post(wifi_connect))
        .route("/api/network/wifi/disconnect", post(wifi_disconnect))
        .route("/api/network/wifi/forget", post(wifi_forget))
        .route("/api/network/wifi/power", post(wifi_power))
        .route("/api/vms/{uuid}/resources", get(get_resources).put(put_resources))
        .route("/api/resources", get(resources_status))
        .route("/api/host/devices", get(host_devices))
        .route("/api/displays", get(displays))
        .route("/api/media/catalog", get(media_catalog))
        .route("/api/media/downloads", get(media_downloads).post(media_download))
        .route("/api/media/downloads/clear", post(media_clear))
        .route("/api/media/downloads/{id}/cancel", post(media_cancel))
        .route("/api/media/usb", get(media_usb))
        .route("/api/media/usb/import", post(media_usb_import))
        .route("/api/media/usb/eject", post(media_usb_eject))
        .route("/api/media/delete", post(media_delete))
        .route("/api/vms/{uuid}/devices", post(attach_device))
        .route("/api/vms/{uuid}/devices/remove", post(detach_device))
        .route("/api/sessions", get(sessions))
        .route("/api/sessions/home", post(session_home))
        .route("/api/sessions/{uuid}", axum::routing::patch(session_update))
        .route("/api/sessions/{uuid}/activate", post(session_activate))
        .route("/api/sessions/{uuid}/close", post(session_close))
}
