pub mod policy;
mod shortcut_registration;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use atimage::{
    resolve_standalone_data_directory, DataDirectoryEnvironment, ServiceSupervisor,
    ServiceSupervisorError, StandaloneService,
};
use policy::{
    auxiliary, input_region_hits, policy_error, validate_control, validate_size, InputRegion,
    ResourceSessions, ShortcutEntry,
};
use serde_json::{json, Value};
use shortcut_registration::{ShortcutRegistrar, ShortcutRegistration};
use tauri::async_runtime::{JoinHandle, Mutex};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

type Result<T> = std::result::Result<T, ServiceSupervisorError>;

struct DesktopService {
    background_enabled: AtomicBool,
    connection_operation: Mutex<()>,
    service: Arc<StandaloneService>,
    resources: Arc<ResourceSessions>,
    forwarder: Mutex<Option<(u64, JoinHandle<()>)>>,
    shortcuts: Mutex<ShortcutRegistration>,
    payloads: StdMutex<HashMap<String, Value>>,
    input_regions: StdMutex<HashMap<String, InputRegion>>,
}

impl DesktopService {
    async fn connect(&self, app: AppHandle) -> Result<()> {
        let _operation = self.connection_operation.lock().await;
        if !self.background_enabled.load(Ordering::Acquire) {
            return Ok(());
        }
        self.service.connect().await?;
        let mut forwarder = self.forwarder.lock().await;
        let generation = self.service.generation();
        if forwarder
            .as_ref()
            .is_some_and(|(existing, _)| *existing == generation)
        {
            return Ok(());
        }
        self.resources.revoke_all();
        if let Some((_, previous)) = forwarder.take() {
            previous.abort();
        }
        let mut events = self.service.subscribe().await?;
        let service = self.service.clone();
        let resources = self.resources.clone();
        *forwarder = Some((
            generation,
            tauri::async_runtime::spawn(async move {
                loop {
                    let event = match events.recv().await {
                        Ok(event) => event,
                        Err(error) if error.to_string().contains("lagged") => continue,
                        Err(_) => break,
                    };
                    match event["type"].as_str() {
                        Some("host.shortcuts.sync") => {
                            let _ = sync_shortcuts(&app, &event).await;
                            if event["entries"] == json!([]) {
                                resources.revoke_all();
                            }
                        }
                        Some("host.ui.open") => {
                            if let Some(id) = event["windowId"].as_str() {
                                let _ = open_auxiliary(&app, id, event["payload"].clone());
                            }
                        }
                        Some("image.resource.release") => {
                            if let Some(id) = event["resourceId"].as_str() {
                                resources.revoke_resource(id);
                            }
                        }
                        _ => {}
                    }
                    if event["type"] != "host.shortcuts.sync" && event["type"] != "host.ui.open" {
                        for (label, window) in app.webview_windows() {
                            if let Ok(event) =
                                with_resource_urls(&service, &resources, &label, event.clone())
                                    .await
                            {
                                let _ = window.emit("image://event", event);
                            }
                        }
                    }
                }
                resources.revoke_all();
                let _ =
                    sync_shortcuts(&app, &json!({"type":"host.shortcuts.sync","entries":[]})).await;
            }),
        ));
        Ok(())
    }

    async fn disconnect(&self, app: &AppHandle) {
        self.background_enabled.store(false, Ordering::Release);
        let _operation = self.connection_operation.lock().await;
        if let Some((_, forwarder)) = self.forwarder.lock().await.take() {
            forwarder.abort();
        }
        self.resources.revoke_all();
        let _ = sync_shortcuts(app, &json!({"type":"host.shortcuts.sync","entries":[]})).await;
        self.service.disconnect().await;
    }
}

async fn sync_shortcuts(app: &AppHandle, event: &Value) -> Result<()> {
    let state = app.state::<DesktopService>();
    if event["entries"] == json!([]) {
        if state.shortcuts.lock().await.clear(&mut AppRegistrar(app)) {
            Ok(())
        } else {
            Err(ServiceSupervisorError::new(
                "IMAGE_SHORTCUT_UNREGISTER_FAILED",
                "Image shortcut unregistration failed",
            ))
        }
    } else {
        shortcut_registration::reconcile(&state.service, &state.shortcuts, &mut AppRegistrar(app))
            .await
    }
}

struct AppRegistrar<'a>(&'a AppHandle);

impl ShortcutRegistrar for AppRegistrar<'_> {
    fn clear(&mut self) -> bool {
        self.0.global_shortcut().unregister_all().is_ok()
    }

    fn register(&mut self, entry: &ShortcutEntry) -> bool {
        let Ok(shortcut) = entry.accelerator.parse::<Shortcut>() else {
            return false;
        };
        let window_id = entry.window_id.clone();
        let payload = entry.payload.clone();
        self.0
            .global_shortcut()
            .on_shortcut(shortcut, move |app, _, event| {
                if event.state == ShortcutState::Pressed {
                    let _ = open_auxiliary(app, &window_id, payload.clone());
                }
            })
            .is_ok()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct OverlayGeometry {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

trait ReusableOverlay {
    fn set_position(&mut self, x: f64, y: f64) -> Result<()>;
    fn set_size(&mut self, width: f64, height: f64) -> Result<()>;
    fn reset_input_region(&mut self) -> Result<()>;
    fn show(&mut self) -> Result<()>;
    fn hide(&mut self) -> Result<()>;
    fn focus(&mut self) -> Result<()>;
    fn emit(&mut self, event: &str, payload: &Value) -> Result<()>;
}

impl ReusableOverlay for WebviewWindow {
    fn set_position(&mut self, x: f64, y: f64) -> Result<()> {
        WebviewWindow::set_position(self, tauri::LogicalPosition::new(x, y))
            .map_err(|_| policy_error())
    }

    fn set_size(&mut self, width: f64, height: f64) -> Result<()> {
        WebviewWindow::set_size(self, tauri::LogicalSize::new(width, height))
            .map_err(|_| policy_error())
    }

    fn reset_input_region(&mut self) -> Result<()> {
        self.set_ignore_cursor_events(false)
            .map_err(|_| policy_error())
    }

    fn show(&mut self) -> Result<()> {
        WebviewWindow::show(self).map_err(|_| policy_error())
    }

    fn hide(&mut self) -> Result<()> {
        WebviewWindow::hide(self).map_err(|_| policy_error())
    }

    fn focus(&mut self) -> Result<()> {
        WebviewWindow::set_focus(self).map_err(|_| policy_error())
    }

    fn emit(&mut self, event: &str, payload: &Value) -> Result<()> {
        Emitter::emit(
            self,
            "image://event",
            json!({"type":event,"payload":payload}),
        )
        .map_err(|_| policy_error())
    }
}

fn overlay_geometry(app: &AppHandle) -> Result<Option<OverlayGeometry>> {
    Ok(app
        .primary_monitor()
        .map_err(|_| policy_error())?
        .map(|monitor| {
            let scale = monitor.scale_factor();
            let position = monitor.position();
            let size = monitor.size();
            OverlayGeometry {
                x: f64::from(position.x) / scale,
                y: f64::from(position.y) / scale,
                width: f64::from(size.width) / scale,
                height: f64::from(size.height) / scale,
            }
        }))
}

fn activate_reused_overlay(
    window: &mut impl ReusableOverlay,
    geometry: Option<OverlayGeometry>,
    event_type: &str,
    payload: &Value,
) -> Result<()> {
    if let Some(geometry) = geometry {
        window.set_position(geometry.x, geometry.y)?;
        window.set_size(geometry.width, geometry.height)?;
    }
    window.reset_input_region()?;
    window.show()?;
    let activation = (|| {
        window.focus()?;
        window.emit("image.window.activated", payload)?;
        window.emit(event_type, payload)
    })();
    if activation.is_err() {
        let _ = window.hide();
    }
    activation
}

fn open_auxiliary(app: &AppHandle, id: &str, payload: Value) -> Result<()> {
    let spec = auxiliary(id, &payload)?;
    let state = app.state::<DesktopService>();
    if spec.overlay {
        if let Some(mut window) = app.get_webview_window(id) {
            state
                .input_regions
                .lock()
                .map_err(|_| policy_error())?
                .remove(id);
            let event_type = if id == "capture-overlay" {
                "image.capture.activated"
            } else {
                "image.recording.toggle"
            };
            return activate_reused_overlay(
                &mut window,
                overlay_geometry(app)?,
                event_type,
                &payload,
            );
        }
    }
    let label = if spec.overlay {
        id.to_string()
    } else {
        format!("pin-{}", uuid::Uuid::new_v4())
    };
    state
        .payloads
        .lock()
        .map_err(|_| policy_error())?
        .insert(label.clone(), payload);
    let mut builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::App(spec.entry.into()))
        .title("AT.Image")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .resizable(!spec.overlay);
    if !spec.overlay {
        builder = builder
            .min_inner_size(64.0, 64.0)
            .max_inner_size(4096.0, 4096.0);
    }
    if spec.overlay {
        if let Some(geometry) = overlay_geometry(app)? {
            builder = builder
                .position(geometry.x, geometry.y)
                .inner_size(geometry.width, geometry.height);
        }
    } else {
        builder = builder.inner_size(480.0, 360.0);
    }
    builder.build().map_err(|_| policy_error())?;
    Ok(())
}

async fn with_resource_urls(
    service: &StandaloneService,
    resources: &ResourceSessions,
    label: &str,
    mut value: Value,
) -> Result<Value> {
    if value["type"] == "image.resource.release" {
        return Ok(value);
    }
    fn ids(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::Object(object) => {
                if let Some(id) = object.get("resourceId").and_then(Value::as_str) {
                    if !found.iter().any(|existing| existing == id) {
                        found.push(id.into());
                    }
                }
                for nested in object.values() {
                    ids(nested, found);
                }
            }
            Value::Array(array) => {
                for nested in array {
                    ids(nested, found);
                }
            }
            _ => {}
        }
    }
    fn attach(value: &mut Value, urls: &HashMap<String, String>) {
        match value {
            Value::Object(object) => {
                if let Some(url) = object
                    .get("resourceId")
                    .and_then(Value::as_str)
                    .and_then(|id| urls.get(id))
                {
                    object.insert("resourceUrl".into(), json!(url));
                }
                for nested in object.values_mut() {
                    attach(nested, urls);
                }
            }
            Value::Array(array) => {
                for nested in array {
                    attach(nested, urls);
                }
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    ids(&value, &mut found);
    let mut urls = HashMap::new();
    for id in found {
        let descriptor = service.resource(&id).await?;
        urls.insert(id, resources.register(label, &descriptor)?);
    }
    attach(&mut value, &urls);
    Ok(value)
}

#[tauri::command]
async fn image_service_connect(service: State<'_, DesktopService>, app: AppHandle) -> Result<()> {
    service.background_enabled.store(true, Ordering::Release);
    service.connect(app).await
}
#[tauri::command]
async fn image_service_disconnect(
    service: State<'_, DesktopService>,
    app: AppHandle,
) -> Result<()> {
    service.disconnect(&app).await;
    Ok(())
}
#[tauri::command]
async fn image_service_request(
    service: State<'_, DesktopService>,
    window: WebviewWindow,
    method: String,
    params: Value,
) -> Result<Value> {
    atimage::protocol::parse_request(&method, params.clone())
        .map_err(|error| ServiceSupervisorError::new(error.code, error.message))?;
    service.background_enabled.store(true, Ordering::Release);
    service.connect(window.app_handle().clone()).await?;
    let result = if matches!(
        method.as_str(),
        "image.capture.shortcut.set"
            | "image.capture.shortcut.get"
            | "image.recording.shortcut.set"
            | "image.recording.shortcut.get"
    ) {
        shortcut_registration::shortcut_request(
            &service.service,
            &service.shortcuts,
            &mut AppRegistrar(window.app_handle()),
            &method,
            params,
        )
        .await?
    } else {
        service.service.request(method, params).await?
    };
    with_resource_urls(&service.service, &service.resources, window.label(), result).await
}
#[tauri::command]
async fn image_resource_url(
    service: State<'_, DesktopService>,
    window: WebviewWindow,
    resource_id: String,
) -> Result<String> {
    let descriptor = service.service.resource(&resource_id).await?;
    service.resources.register(window.label(), &descriptor)
}
#[tauri::command]
fn image_open_auxiliary_window(app: AppHandle, window_id: String, payload: Value) -> Result<()> {
    open_auxiliary(&app, &window_id, payload)
}
#[tauri::command]
async fn image_window_ready(
    service: State<'_, DesktopService>,
    window: WebviewWindow,
) -> Result<()> {
    for event in ready_window_events(&service.service, &service.resources, window.label()).await? {
        window
            .emit("image://event", event)
            .map_err(|_| policy_error())?;
    }
    let payload = service
        .payloads
        .lock()
        .map_err(|_| policy_error())?
        .get(window.label())
        .cloned();
    if window.label().starts_with("pin-") {
        if let Some(mut payload) = payload {
            payload["type"] = json!("image.pin.activated");
            let event = with_resource_urls(
                &service.service,
                &service.resources,
                window.label(),
                payload,
            )
            .await?;
            window
                .emit("image://event", event)
                .map_err(|_| policy_error())?;
        }
    } else if matches!(window.label(), "capture-overlay" | "recording-overlay") {
        if let Some(payload) = payload {
            window
                .emit(
                    "image://event",
                    json!({"type":"image.window.activated","payload":payload}),
                )
                .map_err(|_| policy_error())?;
        }
    }
    Ok(())
}

async fn ready_window_events(
    service: &StandaloneService,
    resources: &ResourceSessions,
    label: &str,
) -> Result<Vec<Value>> {
    let mut replay = Vec::new();
    for event in service.replay_events().await? {
        if event["type"] == "image.recording.completed" {
            if let Ok(event) = with_resource_urls(service, resources, label, event).await {
                replay.push(event);
            }
        }
    }
    Ok(replay)
}
#[tauri::command]
fn image_resize_window(window: WebviewWindow, width: f64, height: f64) -> Result<()> {
    validate_control(window.label(), "resize")?;
    validate_size(width, height)?;
    window
        .set_size(tauri::LogicalSize::new(width, height))
        .map_err(|_| policy_error())
}
#[tauri::command]
fn image_start_window_drag(window: WebviewWindow) -> Result<()> {
    validate_control(window.label(), "drag")?;
    window.start_dragging().map_err(|_| policy_error())
}
#[tauri::command]
fn image_close_window(window: WebviewWindow, retain: bool) -> Result<()> {
    validate_control(window.label(), "close")?;
    match policy::close_action(window.label(), retain) {
        policy::CloseAction::Hide => window.hide(),
        policy::CloseAction::Destroy => window.close(),
    }
    .map_err(|_| policy_error())
}
#[tauri::command]
fn image_set_input_region(
    service: State<'_, DesktopService>,
    window: WebviewWindow,
    region: Option<InputRegion>,
) -> Result<()> {
    validate_control(window.label(), "input-region")?;
    let mut regions = service.input_regions.lock().map_err(|_| policy_error())?;
    if let Some(region) = region {
        validate_size(region.width, region.height)?;
        if !region.x.is_finite() || !region.y.is_finite() || region.x < 0.0 || region.y < 0.0 {
            return Err(policy_error());
        }
        let size = window.inner_size().map_err(|_| policy_error())?;
        let scale = window.scale_factor().map_err(|_| policy_error())?;
        if region.x + region.width > f64::from(size.width) / scale + 1.0
            || region.y + region.height > f64::from(size.height) / scale + 1.0
        {
            return Err(policy_error());
        }
        window.cursor_position().map_err(|_| policy_error())?;
        regions.insert(window.label().into(), region);
    } else {
        regions.remove(window.label());
        window
            .set_ignore_cursor_events(false)
            .map_err(|_| policy_error())?;
    }
    Ok(())
}

fn selected_path(path: tauri_plugin_dialog::FilePath) -> Result<PathBuf> {
    path.into_path().map_err(|_| policy_error())
}
async fn grant(service: &StandaloneService, kind: &str, path: PathBuf) -> Result<Value> {
    let token = service.grant_selection(kind, &path).await?;
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let mut value = json!({"token":token,"name":name});
    if kind == "file" {
        let mime = match path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default()
            .to_lowercase()
            .as_str()
        {
            "png" => "image/png",
            "webp" => "image/webp",
            _ => "image/jpeg",
        };
        value["mime"] = json!(mime);
    }
    Ok(value)
}
#[tauri::command]
async fn image_pick_files(
    app: AppHandle,
    service: State<'_, DesktopService>,
    multiple: bool,
) -> Result<Value> {
    let picker = app
        .dialog()
        .file()
        .add_filter("Images", &["png", "jpg", "jpeg", "webp"]);
    let paths = tauri::async_runtime::spawn_blocking(move || {
        if multiple {
            picker.blocking_pick_files().unwrap_or_default()
        } else {
            picker.blocking_pick_file().into_iter().collect()
        }
    })
    .await
    .map_err(|_| policy_error())?;
    if paths.len() > 100 {
        return Err(policy_error());
    }
    let mut selected = Vec::new();
    for path in paths {
        selected.push(grant(&service.service, "file", selected_path(path)?).await?);
    }
    Ok(Value::Array(selected))
}
#[tauri::command]
async fn image_pick_directory(app: AppHandle, service: State<'_, DesktopService>) -> Result<Value> {
    let path =
        tauri::async_runtime::spawn_blocking(move || app.dialog().file().blocking_pick_folder())
            .await
            .map_err(|_| policy_error())?;
    match path {
        Some(path) => grant(&service.service, "directory", selected_path(path)?).await,
        None => Ok(Value::Null),
    }
}
#[tauri::command]
async fn image_pick_save_path(
    app: AppHandle,
    service: State<'_, DesktopService>,
    suggested_name: String,
) -> Result<Value> {
    if suggested_name.len() > 200
        || suggested_name.is_empty()
        || suggested_name
            .chars()
            .any(|character| character.is_control() || matches!(character, '/' | '\\'))
    {
        return Err(policy_error());
    }
    let path = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_file_name(suggested_name)
            .blocking_save_file()
    })
    .await
    .map_err(|_| policy_error())?;
    match path {
        Some(path) => grant(&service.service, "save", selected_path(path)?).await,
        None => Ok(Value::Null),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(|app| {
            let data = standalone_data_directory()?;
            let supervisor = ServiceSupervisor::new(
                data.join("service.endpoint.json"),
                data.clone(),
                service_executable(app)?,
                "atimage-standalone",
                env!("CARGO_PKG_VERSION"),
                Duration::from_secs(10),
            );
            app.manage(DesktopService {
                background_enabled: AtomicBool::new(true),
                connection_operation: Mutex::new(()),
                service: Arc::new(StandaloneService::new(supervisor)),
                resources: Arc::new(ResourceSessions::new(data)),
                forwarder: Mutex::new(None),
                shortcuts: Mutex::new(ShortcutRegistration::default()),
                payloads: StdMutex::new(HashMap::new()),
                input_regions: StdMutex::new(HashMap::new()),
            });
            let hit_test_app = app.handle().clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_millis(16));
                let state = hit_test_app.state::<DesktopService>();
                let regions = match state.input_regions.lock() {
                    Ok(regions) => regions.clone(),
                    Err(_) => break,
                };
                for (label, region) in regions {
                    if let Some(window) = hit_test_app.get_webview_window(&label) {
                        if let (Ok(cursor), Ok(position), Ok(scale)) = (
                            window.cursor_position(),
                            window.outer_position(),
                            window.scale_factor(),
                        ) {
                            let hit = input_region_hits(
                                Some(&region),
                                (cursor.x - f64::from(position.x)) / scale,
                                (cursor.y - f64::from(position.y)) / scale,
                            );
                            let _ = window.set_ignore_cursor_events(!hit);
                        }
                    }
                }
            });
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut recovery = tokio::time::interval(Duration::from_millis(500));
                loop {
                    recovery.tick().await;
                    let state = handle.state::<DesktopService>();
                    if state.background_enabled.load(Ordering::Acquire) {
                        let _ = state.connect(handle.clone()).await;
                    }
                }
            });
            Ok(())
        })
        .register_asynchronous_uri_scheme_protocol(
            "image-resource",
            |context, request, responder| {
                let app = context.app_handle().clone();
                let label = context.webview_label().to_owned();
                std::thread::spawn(move || {
                    let state = app.state::<DesktopService>();
                    let token = request.uri().path().trim_start_matches('/');
                    let result = if matches!(request.method().as_str(), "GET" | "HEAD") {
                        state.resources.read_method(
                            &label,
                            token,
                            request
                                .headers()
                                .get("Range")
                                .and_then(|value| value.to_str().ok()),
                            request.method() == "HEAD",
                        )
                    } else {
                        Err(policy_error())
                    };
                    let response = match result {
                        Ok(body) => {
                            let mut response = tauri::http::Response::builder()
                                .status(body.status)
                                .header("Content-Type", body.mime)
                                .header("Content-Length", body.length.to_string())
                                .header("Accept-Ranges", "bytes")
                                .header("Cache-Control", "no-store")
                                .header("X-Content-Type-Options", "nosniff");
                            if let Some(origin) = request
                                .headers()
                                .get("Origin")
                                .and_then(|origin| origin.to_str().ok())
                                .and_then(policy::resource_origin)
                            {
                                response = response
                                    .header("Access-Control-Allow-Origin", origin)
                                    .header("Vary", "Origin");
                            }
                            if let Some(range) = body.content_range {
                                response = response.header("Content-Range", range);
                            }
                            response.body(body.bytes).unwrap()
                        }
                        Err(_) => tauri::http::Response::builder()
                            .status(404)
                            .body(Vec::new())
                            .unwrap(),
                    };
                    responder.respond(response);
                });
            },
        )
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
            if let tauri::WindowEvent::Destroyed = event {
                let state = window.app_handle().state::<DesktopService>();
                state.resources.revoke_window(window.label());
                if let Ok(mut regions) = state.input_regions.lock() {
                    regions.remove(window.label());
                }
                if let Ok(mut payloads) = state.payloads.lock() {
                    payloads.remove(window.label());
                };
            }
        })
        .on_page_load(|window, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                window
                    .app_handle()
                    .state::<DesktopService>()
                    .resources
                    .revoke_window(window.label());
            }
        })
        .invoke_handler(tauri::generate_handler![
            image_service_connect,
            image_service_request,
            image_service_disconnect,
            image_resource_url,
            image_pick_files,
            image_pick_directory,
            image_pick_save_path,
            image_open_auxiliary_window,
            image_window_ready,
            image_resize_window,
            image_start_window_drag,
            image_set_input_region,
            image_close_window
        ])
        .build(tauri::generate_context!())
        .expect("failed to run AT.Image");
    app.run(|app, event| {
        if matches!(event, tauri::RunEvent::Exit) {
            let _ = app.global_shortcut().unregister_all();
            app.state::<DesktopService>().resources.revoke_all();
        }
    });
}

fn standalone_data_directory() -> std::result::Result<PathBuf, Box<dyn std::error::Error>> {
    resolve_standalone_data_directory(
        std::env::consts::OS,
        &DataDirectoryEnvironment {
            home: std::env::var_os("HOME").map(PathBuf::from),
            app_data: std::env::var_os("APPDATA").map(PathBuf::from),
            xdg_data: std::env::var_os("XDG_DATA_HOME").map(PathBuf::from),
        },
    )
    .map_err(Into::into)
}
fn service_executable(
    _app: &tauri::App,
) -> std::result::Result<PathBuf, Box<dyn std::error::Error>> {
    #[cfg(debug_assertions)]
    {
        return Ok(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target/debug/atimage-service"));
    }
    #[cfg(not(debug_assertions))]
    {
        let name = if cfg!(windows) {
            "atimage-service.exe"
        } else {
            "atimage-service"
        };
        let executable = std::env::current_exe()?;
        let sibling = executable.parent().ok_or_else(policy_error)?.join(name);
        if sibling.is_file() {
            return Ok(sibling);
        }
        Ok(_app.path().resource_dir()?.join(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestOverlay {
        calls: Vec<String>,
        failing_event: Option<&'static str>,
    }

    impl Default for TestOverlay {
        fn default() -> Self {
            Self {
                calls: Vec::new(),
                failing_event: None,
            }
        }
    }

    impl ReusableOverlay for TestOverlay {
        fn set_position(&mut self, x: f64, y: f64) -> Result<()> {
            self.calls.push(format!("position:{x}:{y}"));
            Ok(())
        }

        fn set_size(&mut self, width: f64, height: f64) -> Result<()> {
            self.calls.push(format!("size:{width}:{height}"));
            Ok(())
        }

        fn reset_input_region(&mut self) -> Result<()> {
            self.calls.push("reset-input-region".into());
            Ok(())
        }

        fn show(&mut self) -> Result<()> {
            self.calls.push("show".into());
            Ok(())
        }

        fn hide(&mut self) -> Result<()> {
            self.calls.push("hide".into());
            Ok(())
        }

        fn focus(&mut self) -> Result<()> {
            self.calls.push("focus".into());
            Ok(())
        }

        fn emit(&mut self, event: &str, _payload: &Value) -> Result<()> {
            self.calls.push(format!("emit:{event}"));
            if self.failing_event == Some(event) {
                Err(policy_error())
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn reused_overlay_refreshes_current_monitor_geometry_before_activation() {
        let mut overlay = TestOverlay::default();

        activate_reused_overlay(
            &mut overlay,
            Some(OverlayGeometry {
                x: -1280.0,
                y: 0.0,
                width: 1280.0,
                height: 720.0,
            }),
            "image.capture.activated",
            &json!({"source":"globalShortcut"}),
        )
        .unwrap();

        assert_eq!(
            overlay.calls,
            [
                "position:-1280:0",
                "size:1280:720",
                "reset-input-region",
                "show",
                "focus",
                "emit:image.window.activated",
                "emit:image.capture.activated",
            ]
        );
    }

    #[test]
    fn reused_overlay_is_hidden_again_when_activation_fails() {
        let mut overlay = TestOverlay {
            calls: Vec::new(),
            failing_event: Some("image.capture.activated"),
        };

        let result = activate_reused_overlay(
            &mut overlay,
            None,
            "image.capture.activated",
            &json!({"source":"globalShortcut"}),
        );

        assert!(result.is_err());
        assert_eq!(
            overlay.calls,
            [
                "reset-input-region",
                "show",
                "focus",
                "emit:image.window.activated",
                "emit:image.capture.activated",
                "hide",
            ]
        );
    }

    #[test]
    fn resource_release_is_forwarded_after_the_service_resource_is_gone() {
        let root = tempfile::tempdir().unwrap();
        let supervisor = ServiceSupervisor::new(
            root.path().join("endpoint"),
            root.path().into(),
            root.path().join("unused"),
            "test",
            "1",
            Duration::from_secs(1),
        );
        let service = StandaloneService::new(supervisor);
        let resources = ResourceSessions::new(root.path().into());
        let release = json!({"type":"image.resource.release","resourceId":"gone"});
        let forwarded = tauri::async_runtime::block_on(with_resource_urls(
            &service,
            &resources,
            "main",
            release.clone(),
        ))
        .unwrap();
        assert_eq!(forwarded, release);
    }

    #[test]
    fn a_ready_frontend_receives_completion_after_the_bootstrap_forwarder_consumed_it() {
        tauri::async_runtime::block_on(async {
            let root = tempfile::tempdir().unwrap();
            let domain = Arc::new(atimage::ImageService::new(root.path(), "g").unwrap());
            let session = domain
                .request(
                    "image.recording.file.begin",
                    json!({"mime":"video/webm","extension":"webm"}),
                )
                .unwrap()["sessionId"]
                .clone();
            domain
                .request(
                    "image.recording.file.append",
                    json!({"sessionId":session,"sequence":0,"base64":"GkXfow=="}),
                )
                .unwrap();
            let completed = domain.request("image.recording.file.finish", json!({"sessionId":session,"extension":"webm","byteLength":4,"sha256":"5fd872525fa77d054b86ca7b50927b4d1f860b21ab2b166fdf6c3ed3c4b5d0bc"})).unwrap();
            let endpoint = root.path().join("endpoint.json");
            let server = atimage::ServiceServer::bind_with_service(
                endpoint.clone(),
                root.path().into(),
                env!("CARGO_PKG_VERSION"),
                domain,
            )
            .await
            .unwrap();
            let stop = server.stop_handle();
            let running = tauri::async_runtime::spawn(server.run());
            let service = StandaloneService::new(ServiceSupervisor::new(
                endpoint,
                root.path().into(),
                root.path().join("unused"),
                "test",
                env!("CARGO_PKG_VERSION"),
                Duration::from_secs(1),
            ));
            service.connect().await.unwrap();
            let mut bootstrap = service.subscribe().await.unwrap();
            while bootstrap.recv().await.unwrap()["type"] != "image.recording.completed" {}
            drop(bootstrap);
            let resources = ResourceSessions::new(root.path().into());
            let replay = ready_window_events(&service, &resources, "main")
                .await
                .unwrap();
            assert_eq!(
                replay.len(),
                1,
                "frontend readiness must replay the current recording"
            );
            assert_eq!(replay[0]["resourceId"], completed["resourceId"]);
            assert!(replay[0]["resourceUrl"].is_string());
            service
                .request(
                    "image.recording.discard",
                    json!({"resourceId":completed["resourceId"]}),
                )
                .await
                .unwrap();
            assert!(ready_window_events(&service, &resources, "main")
                .await
                .unwrap()
                .is_empty());
            stop.notify_one();
            running.await.unwrap().unwrap();
        });
    }
}
