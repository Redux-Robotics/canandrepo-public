// Copyright 2025+ Bagholders of Redux Robotics
//
// This Source Code Form is subject to the terms of the Mozilla
// Public License v. 2.0. If a copy of the MPL was not distributed
// with this file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::HashSet;
use std::rc::Rc;

use rdxcfg_protocol::BusOpenSuccess;
use rdxcfg_protocol::DeviceListEntry;
use rdxcfg_protocol::FIFOCoreError;
use rdxcfg_protocol::FetchSetting;
use rdxcfg_protocol::InConflict;
use rdxcfg_protocol::ListBuses;
use rdxcfg_protocol::OtaFlashState;
use rdxcfg_protocol::OtaFlashStatus;
use rdxcfg_protocol::ReduxDeviceKey;
use rdxcfg_protocol::ReduxDeviceType;
use rdxota_manifest::FwManifest;
use serial_numer::SerialNumer;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Document, Element, HtmlButtonElement, HtmlElement, HtmlFieldSetElement, HtmlInputElement,
    HtmlLabelElement, HtmlOptionElement, HtmlProgressElement, HtmlSelectElement, Request,
    RequestInit, Response, Window,
};

// ---------------------------------------------------------------------------
// Application state
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct DeviceRow {
    device_type: ReduxDeviceType,
    serial: Option<SerialNumer>,
    row: Element,
}

struct AppState {
    poller_interval: Option<i32>,
    poller_closure: Option<Closure<dyn Fn()>>,
    devices: HashMap<ReduxDeviceKey, DeviceRow>,
    selected_device_key: Option<ReduxDeviceKey>,
    selected_serial: Option<SerialNumer>,
    arb_id_rows: HashMap<String, Element>,
    fw_manifest: FwManifest,
    fw_manifest_loaded: bool,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            poller_interval: None,
            poller_closure: None,
            devices: HashMap::new(),
            selected_device_key: None,
            selected_serial: None,
            arb_id_rows: HashMap::new(),
            fw_manifest: FwManifest::default(),
            fw_manifest_loaded: false,
        }
    }
}

impl AppState {
    pub fn selected_device(&self) -> Option<ReduxDeviceType> {
        let device_key = &self.selected_device_key?;
        self.devices.get(device_key).map(|d| d.device_type.clone())
    }

    pub fn selected_device_hex(&self) -> Option<String> {
        let device_key = &self.selected_device_key?;
        Some(format!("{:08x}", device_key.id().as_u32()))
    }

    pub fn clear_devices(&mut self) {
        for (_, device_row) in self.devices.drain() {
            device_row.row.remove();
        }
        self.selected_device_key = None;
        self.selected_serial = None;
    }
}

// ---------------------------------------------------------------------------
// DOM / window helpers
// ---------------------------------------------------------------------------

fn window() -> Window {
    web_sys::window().expect("no window")
}

fn document() -> Document {
    window().document().expect("no document")
}

fn qs(selector: &str) -> Element {
    document()
        .query_selector(selector)
        .expect("query_selector failed")
        .unwrap_or_else(|| panic!("element not found: {}", selector))
}

fn qs_opt(selector: &str) -> Option<Element> {
    document().query_selector(selector).ok().flatten()
}

fn set_display(selector: &str, value: &str) {
    qs(selector)
        .dyn_into::<HtmlElement>()
        .unwrap()
        .style()
        .set_property("display", value)
        .unwrap();
}

fn set_inner_text(selector: &str, text: &str) {
    qs(selector)
        .dyn_into::<HtmlElement>()
        .unwrap()
        .set_inner_text(text);
}

fn set_text_content(selector: &str, text: &str) {
    qs(selector).set_text_content(Some(text));
}

fn set_fieldset_disabled(id: &str, disabled: bool) {
    get_element_by_id::<HtmlFieldSetElement>(id).set_disabled(disabled);
}

fn set_button_disabled(id: &str, disabled: bool) {
    document()
        .get_element_by_id(id)
        .unwrap()
        .dyn_into::<HtmlButtonElement>()
        .unwrap()
        .set_disabled(disabled);
}

fn wrap_in(tag: &str, child: &Element) -> Element {
    let el = document().create_element(tag).unwrap();
    el.append_child(child).unwrap();
    el
}

fn queue_re_hide(selector: &'static str, delay_ms: i32) {
    set_display(selector, "block");
    let cb = Closure::once(Box::new(move || set_display(selector, "none")));
    window()
        .set_timeout_with_callback_and_timeout_and_arguments_0(
            cb.as_ref().unchecked_ref(),
            delay_ms,
        )
        .unwrap();
    cb.forget();
}

fn get_element_by_id<T: JsCast>(id: &str) -> T {
    document()
        .get_element_by_id(id)
        .unwrap()
        .dyn_into::<T>()
        .unwrap()
}

// ---------------------------------------------------------------------------
// HTTP helpers
// ---------------------------------------------------------------------------

fn console_error(msg: &str) {
    web_sys::console::error_1(&JsValue::from_str(msg));
}

async fn log_http_error(url: &str, resp: &Response) {
    let status = resp.status();
    let body = match resp.text() {
        Ok(promise) => match JsFuture::from(promise).await {
            Ok(text) => text.as_string().unwrap_or_default(),
            Err(_) => "<body not readable>".to_owned(),
        },
        Err(_) => "<body not readable>".to_owned(),
    };
    console_error(&format!("[configurator] {url} -> HTTP {status}: {body}"));
}

async fn fetch_text(url: &str) -> Result<String, ()> {
    let resp: Response = JsFuture::from(window().fetch_with_str(url))
        .await
        .map_err(|_| ())?
        .dyn_into()
        .map_err(|_| ())?;
    if !resp.ok() {
        log_http_error(url, &resp).await;
        return Err(());
    }
    let text = JsFuture::from(resp.text().map_err(|_| ())?)
        .await
        .map_err(|_| ())?;
    Ok(text.as_string().unwrap_or_default())
}

async fn fetch_ok(url: &str) -> bool {
    let response = match JsFuture::from(window().fetch_with_str(url)).await {
        Ok(value) => value.dyn_into::<Response>(),
        Err(e) => {
            console_error(&format!("[configurator] {url}: fetch failed: {e:?}"));
            return false;
        }
    };
    match response {
        Ok(resp) if resp.ok() => true,
        Ok(resp) => {
            log_http_error(url, &resp).await;
            false
        }
        Err(e) => {
            console_error(&format!("[configurator] {url}: bad response: {e:?}"));
            false
        }
    }
}

async fn fetch_response(url: &str) -> Result<Response, ()> {
    JsFuture::from(window().fetch_with_str(url))
        .await
        .map_err(|_| ())?
        .dyn_into::<Response>()
        .map_err(|_| ())
}

async fn post_file(url: &str, file: &web_sys::File) -> Result<(), JsValue> {
    let opts = RequestInit::new();
    opts.set_method("POST");
    opts.set_body(file.as_ref() as &web_sys::Blob as &wasm_bindgen::JsValue);
    let req = Request::new_with_str_and_init(url, &opts)?;
    req.headers()
        .set("Content-Type", "application/octet-stream")?;
    let response: Response = JsFuture::from(window().fetch_with_request(&req))
        .await?
        .dyn_into()?;
    if !response.ok() {
        let status = response.status();
        log_http_error(url, &response).await;
        return Err(JsValue::from_str(&format!("HTTP {status}")));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Settings pane
// ---------------------------------------------------------------------------

const NAME_0: u8 = 1;
const NAME_1: u8 = 2;
const NAME_2: u8 = 3;
const SERIAL_NUMER: u8 = 5;
const FIRMWARE_VERSION: u8 = 6;

fn reload_settings_pane(settings: &HashMap<u8, [u8; 6]>) {
    if let Some(fv) = settings.get(&FIRMWARE_VERSION) {
        let major = u16::from_le_bytes([fv[2], fv[3]]);
        set_text_content(
            "#firmware-version-display",
            &format!("Firmware version: {}.{}.{}", major, fv[1], fv[0]),
        );
    } else {
        set_text_content("#firmware-version-display", "Firmware version: unknown");
    }

    if let Some(sn) = settings.get(&SERIAL_NUMER) {
        set_text_content(
            "#serial-numer-display",
            &format!("Serial number: {}", SerialNumer::new(*sn)),
        );
    } else {
        set_text_content("#serial-numer-display", "Serial number: unknown");
    }

    let name_str = match (
        settings.get(&NAME_0),
        settings.get(&NAME_1),
        settings.get(&NAME_2),
    ) {
        (Some(n0), Some(n1), Some(n2)) => {
            let bytes: Vec<u8> = n0
                .iter()
                .chain(n1.iter())
                .chain(n2.iter())
                .take_while(|&&b| b != 0)
                .copied()
                .collect();
            String::from_utf8_lossy(&bytes).into_owned()
        }
        _ => String::new(),
    };
    get_element_by_id::<HtmlInputElement>("device-name-setting").set_value(&name_str);
}

// ---------------------------------------------------------------------------
// ID conflict serial list
// ---------------------------------------------------------------------------

fn update_id_conflict_serials(state: &Rc<RefCell<AppState>>) {
    let mut st = state.borrow_mut();

    let serials: Vec<SerialNumer> = match st.selected_device() {
        Some(ReduxDeviceType::InConflict(in_conflict)) => in_conflict.devices_detected.clone(),
        _ => {
            // select the only available device if it exists
            if let Some(el) = qs_opt("#arb-id-deconflict") {
                el.dyn_into::<HtmlInputElement>().unwrap().set_checked(true);
            }
            return;
        }
    };

    let serial_set: std::collections::HashSet<String> =
        serials.iter().map(SerialNumer::to_string).collect();

    let doc = document();
    let list_el = doc.get_element_by_id("arb-id-select-list").unwrap();

    for serial in &serials {
        let serial_string = serial.to_string();
        if st.arb_id_rows.contains_key(&serial_string) {
            continue;
        }
        let outer_div = doc.create_element("div").unwrap();
        outer_div.set_class_name("arb-id-select");

        let input_id = format!("arb-id-{serial}");
        let sel = doc.create_element("input").unwrap();
        let sel_input = sel.clone().dyn_into::<HtmlInputElement>().unwrap();
        sel_input.set_attribute("type", "radio").unwrap();
        sel_input.set_id(&input_id);
        sel_input.set_name("arb-id-select");
        sel_input.set_value(&serial_string);

        let label_el = doc.create_element("label").unwrap();
        label_el.set_attribute("for", &input_id).unwrap();
        label_el
            .clone()
            .dyn_into::<HtmlLabelElement>()
            .unwrap()
            .set_inner_text(&format!("Serial {serial}"));

        outer_div.append_child(&sel).unwrap();
        outer_div.append_child(&label_el).unwrap();

        list_el.append_child(&outer_div).unwrap();
        st.arb_id_rows.insert(serial_string, outer_div);
    }

    let to_remove: Vec<String> = st
        .arb_id_rows
        .keys()
        .filter(|s| !serial_set.contains(s.as_str()))
        .cloned()
        .collect();

    for serial in to_remove {
        if let Some(radio) = qs_opt(&format!("#arb-id-{serial}")) {
            // deselect the element we're about to remove
            if radio.dyn_into::<HtmlInputElement>().unwrap().checked() {
                qs_opt("#arb-id-deconflict")
                    .unwrap()
                    .dyn_into::<HtmlInputElement>()
                    .unwrap()
                    .set_checked(true);
            }
        }
        if let Some(row) = st.arb_id_rows.remove(&serial) {
            row.remove();
        }
    }
}

// ---------------------------------------------------------------------------
// OTA polling
// ---------------------------------------------------------------------------

async fn poll_ota(state: &Rc<RefCell<AppState>>) {
    const NOT_STARTED: &str = "Firmware update not started.";

    let (bus, hex_id) = {
        let st = state.borrow();
        let bus_value = get_element_by_id::<HtmlSelectElement>("bus-select").value();
        (bus_value, st.selected_device_hex())
    };

    let progress_el = get_element_by_id::<HtmlProgressElement>("ota-progress");

    let Some(hex_id) = hex_id else {
        progress_el.set_value(0.0);
        set_text_content("#ota-status", NOT_STARTED);
        return;
    };

    let Ok(text) = fetch_text(&format!("/ota/{bus}/{hex_id}/status")).await else {
        return;
    };
    let Ok(status) = serde_json::from_str::<OtaFlashStatus>(&text) else {
        return;
    };

    let pct = status.pct_progress;
    progress_el.set_value(pct);

    match status.state {
        OtaFlashState::None => set_text_content("#ota-status", NOT_STARTED),
        OtaFlashState::Running => {
            let speed_kib = status.speed / 1024.0;
            set_text_content(
                "#ota-status",
                &format!("{pct:.2}% uploaded ({speed_kib:.3} KiB/s)"),
            );
            let s = state.clone();
            let cb = Closure::once(Box::new(move || {
                spawn_local(async move { poll_ota(&s).await });
            }));
            window()
                .set_timeout_with_callback_and_timeout_and_arguments_0(
                    cb.as_ref().unchecked_ref(),
                    100,
                )
                .unwrap();
            cb.forget();
        }
        OtaFlashState::Fail => {
            let msg = format!(
                "Upload failed: {}",
                status
                    .error_text
                    .as_deref()
                    .unwrap_or("Unknown, check robot logs")
            );
            set_text_content("#ota-status", &msg);
        }
        OtaFlashState::Abort => set_text_content("#ota-status", "Upload aborted!"),
        OtaFlashState::Finished => {
            set_text_content("#ota-status", "Firmware upload finished!");
            let s = state.clone();
            let cb = Closure::once(Box::new(move || {
                spawn_local(async move { refresh_settings(&s, None).await });
            }));
            window()
                .set_timeout_with_callback_and_timeout_and_arguments_0(
                    cb.as_ref().unchecked_ref(),
                    100,
                )
                .unwrap();
            cb.forget();
        } //other => {
          //    web_sys::console::warn_1(&format!("Unknown OTA state: {other:?}").into());
          //}
    }
}

// ---------------------------------------------------------------------------
// Bundled firmware selection
// ---------------------------------------------------------------------------

const FW_SELECT_IDLE: &str = "";
const FW_SELECT_MANUAL: &str = "manual";
const FW_SELECT_PREFIX: &str = "fw:";

fn append_select_option(select: &HtmlSelectElement, value: &str, text: &str) {
    let option = document()
        .create_element("option")
        .unwrap()
        .dyn_into::<HtmlOptionElement>()
        .unwrap();
    option.set_value(value);
    option.set_text(text);
    select.append_child(&option).unwrap();
}

fn sync_ota_upload_visibility() {
    let selected = get_element_by_id::<HtmlSelectElement>("ota-firmware-select").value();
    set_display(
        "#ota-upload-row",
        if selected == FW_SELECT_MANUAL {
            "block"
        } else {
            "none"
        },
    );
}

fn populate_firmware_options(state: &Rc<RefCell<AppState>>, reset_selection: bool) {
    let select = get_element_by_id::<HtmlSelectElement>("ota-firmware-select");
    let prev_value = select.value();

    let options: Vec<(String, String)> = {
        let st = state.borrow();
        let in_conflict = st.selected_device().is_some_and(|d| d.in_conflict());
        match st.selected_serial {
            Some(serial) if !in_conflict => st
                .fw_manifest
                .matching_firmwares_with_device(serial)
                .into_iter()
                .map(|(dev, fw)| {
                    let value = format!("{FW_SELECT_PREFIX}{}", fw.path);
                    let label = if fw.version.starts_with(['v', 'V']) {
                        format!("{} {}", dev.name, fw.version)
                    } else {
                        format!("{} v{}", dev.name, fw.version)
                    };
                    (value, label)
                })
                .collect(),
            _ => Vec::new(),
        }
    };

    select.set_inner_html("");
    append_select_option(&select, FW_SELECT_IDLE, "-- Select Firmware --");
    append_select_option(&select, FW_SELECT_MANUAL, "Manual File Selection");

    let mut prev_still_valid = prev_value == FW_SELECT_IDLE || prev_value == FW_SELECT_MANUAL;
    for (value, label) in &options {
        if value == &prev_value {
            prev_still_valid = true;
        }
        append_select_option(&select, value, label);
    }

    if !reset_selection && prev_still_valid {
        select.set_value(&prev_value);
    } else {
        select.set_value(FW_SELECT_IDLE);
    }
    sync_ota_upload_visibility();
}

async fn fetch_firmware_manifest(state: &Rc<RefCell<AppState>>) {
    let Ok(text) = fetch_text("/firmware/schema.json").await else {
        return;
    };
    match serde_json::from_str::<FwManifest>(&text) {
        Ok(manifest) => {
            {
                let mut st = state.borrow_mut();
                st.fw_manifest = manifest;
                st.fw_manifest_loaded = true;
            }
            populate_firmware_options(state, false);
        }
        Err(e) => {
            console_error(&format!(
                "[configurator] /firmware/schema.json: invalid manifest JSON: {e}"
            ));
        }
    }
}

// ---------------------------------------------------------------------------
// Settings refresh
// ---------------------------------------------------------------------------

async fn refresh_settings(state: &Rc<RefCell<AppState>>, status_msg: Option<&str>) {
    let (bus, hex_id) = {
        let st = state.borrow();
        let bus_value = get_element_by_id::<HtmlSelectElement>("bus-select").value();
        let Some(hex_id) = st.selected_device_hex() else {
            return;
        };
        (bus_value, hex_id)
    };

    let mut settings: HashMap<u8, [u8; 6]> = HashMap::new();
    for &index in &[NAME_0, NAME_1, NAME_2, SERIAL_NUMER, FIRMWARE_VERSION] {
        for _ in 0..5u8 {
            let url =
                format!("/sessions/{bus}/devices/{hex_id}/fetch_setting?index={index}&wait=20",);
            if let Ok(text) = fetch_text(&url).await {
                if let Ok(Some(s)) = serde_json::from_str::<Option<FetchSetting>>(&text) {
                    settings.insert(index, s.data);
                    break;
                }
            }
        }
    }

    // Ignore stale results if the user switched devices while requests were in flight.
    if state.borrow().selected_device_hex().as_deref() != Some(hex_id.as_str()) {
        return;
    }

    reload_settings_pane(&settings);
    if let Some(sn) = settings.get(&SERIAL_NUMER) {
        let serial = SerialNumer::new(*sn);
        state.borrow_mut().selected_serial = Some(serial);
        populate_firmware_options(state, false);
    }

    if let Some(msg) = status_msg {
        queue_re_hide("#device-info-status", 1000);
        set_text_content("#device-info-status", msg);
    }
}

// ---------------------------------------------------------------------------
// Load selection (device detail pane)
// ---------------------------------------------------------------------------

async fn load_selection(state: &Rc<RefCell<AppState>>, device_key: Option<ReduxDeviceKey>) {
    let found = device_key.and_then(|key| {
        let row = state.borrow().devices.get(&key)?.clone();
        Some((key, row.device_type, row.serial))
    });
    let (key, device, row_serial) = if let Some(found) = found {
        found
    } else {
        {
            let mut st = state.borrow_mut();
            st.selected_device_key = None;
            st.selected_serial = None;
        }
        reload_settings_pane(&HashMap::new());
        populate_firmware_options(state, true);
        set_inner_text("#device-title", "No device selected");
        set_fieldset_disabled("can-id-fieldset", true);
        set_fieldset_disabled("device-blink-fieldset", true);
        set_fieldset_disabled("firmware-update-fieldset", true);
        set_fieldset_disabled("device-info-fieldset", true);
        set_display("#can-id-would-conflict", "none");
        set_display("#id-conflict-fieldset", "none");
        if let Some(checked) = qs_opt("input[name='device-key-select']:checked") {
            checked
                .dyn_into::<HtmlInputElement>()
                .unwrap()
                .set_checked(false);
        }
        update_id_conflict_serials(state);
        poll_ota(state).await;
        return;
    };

    set_inner_text(
        "#device-title",
        &format!("{} ID {}", device.name(), key.dev_id),
    );

    let can_id_input = get_element_by_id::<HtmlInputElement>("can-id-input");
    let prev_key = state.borrow().selected_device_key;

    // clear ota upload if we have changed device types
    if prev_key.map(|k| k.dev_type) != Some(key.dev_type) {
        get_element_by_id::<HtmlInputElement>("ota-upload").set_value("");
    }

    if prev_key != Some(key) {
        can_id_input.set_value(&key.dev_id.to_string());
        set_display("#can-id-would-conflict", "none");
        {
            let mut st = state.borrow_mut();
            st.selected_device_key = Some(key);
            st.selected_serial = if device.in_conflict() {
                None
            } else {
                row_serial
            };
        }
        populate_firmware_options(state, true);
        // update the settings if possible
        if device.in_conflict() {
            reload_settings_pane(&HashMap::new());
        } else {
            refresh_settings(state, None).await;
        }
    } else {
        {
            let mut st = state.borrow_mut();
            st.selected_device_key = Some(key);
            if device.in_conflict() {
                st.selected_serial = None;
            } else if st.selected_serial.is_none() && row_serial.is_some() {
                st.selected_serial = row_serial;
            }
        }
        populate_firmware_options(state, false);
    }
    // device.variant == "InConflict" && device.authorized_serial.is_none();
    let device_inactive = matches!(
        device,
        ReduxDeviceType::InConflict(InConflict {
            authorized: None,
            ..
        })
    );
    set_fieldset_disabled("can-id-fieldset", device_inactive);
    set_fieldset_disabled("device-blink-fieldset", device_inactive);
    set_fieldset_disabled("firmware-update-fieldset", device.in_conflict());
    set_fieldset_disabled("device-info-fieldset", device.in_conflict());
    get_element_by_id::<HtmlButtonElement>("set-name-setting")
        .set_disabled(device.in_conflict() || device.is_bootloader());

    if device.in_conflict() {
        set_display("#id-conflict-fieldset", "block");
        update_id_conflict_serials(state);
    } else {
        set_display("#id-conflict-fieldset", "none");
    }
    poll_ota(state).await;
}

// ---------------------------------------------------------------------------
// Bus polling
// ---------------------------------------------------------------------------

async fn poll(state: &Rc<RefCell<AppState>>) {
    let bus = get_element_by_id::<HtmlSelectElement>("bus-select").value();
    if bus.is_empty() {
        return;
    }

    let url = format!("/sessions/{bus}/devices/list");
    let resp = match fetch_response(&url).await {
        Ok(r) => r,
        Err(_) => {
            set_display("#disconnected-banner", "block");
            return;
        }
    };

    let status = resp.status();
    let text = match JsFuture::from(resp.text().unwrap()).await {
        Ok(t) => t.as_string().unwrap_or_default(),
        Err(_) => return,
    };

    if !resp.ok() {
        set_display("#disconnected-banner", "block");
        console_error(&format!("[configurator] {url} -> HTTP {status}: {text}"));
        return;
    }
    set_display("#disconnected-banner", "none");

    let device_list = match serde_json::from_str::<Vec<DeviceListEntry>>(&text) {
        Ok(v) => v,
        Err(e) => {
            console_error(&format!(
                "[configurator] {url}: invalid device list JSON: {e}; body: {text}"
            ));
            return;
        }
    };

    let doc = document();
    let table_body = doc.get_element_by_id("device-list-table-body").unwrap();

    let selected_key = state.borrow().selected_device_key.clone();
    let extant_devices = device_list
        .iter()
        .map(|v| v.key)
        .collect::<HashSet<ReduxDeviceKey>>();
    for DeviceListEntry {
        key: device_key,
        device: device_type,
        serial,
    } in device_list
    {
        // Take the values out before the body: an `if let` scrutinee borrow lives for
        // the whole body, and the body needs to mutably borrow the state again.
        let existing = state.borrow().devices.get(&device_key).cloned();
        if let Some(existing_row) = existing {
            let DeviceRow {
                device_type: existing_type,
                serial: existing_serial,
                row,
            } = existing_row;
            // Update existing row name if changed
            if let Some(name_el) = row.query_selector(".device-name").ok().flatten() {
                let name_html = name_el.dyn_into::<HtmlElement>().unwrap();
                let name = device_type.name();
                if name_html.inner_text() != name {
                    name_html.set_inner_text(&name);
                }
            }

            let changed = !existing_type.same_device(&device_type);
            let serial_updated = serial.is_some() && serial != existing_serial;
            let in_conflict = device_type.in_conflict();
            // Keep the cached type current: the selection pane and conflict controls
            // read it from state rather than from the freshly polled value.
            state.borrow_mut().devices.insert(
                device_key,
                DeviceRow {
                    device_type,
                    serial: serial.or(existing_serial),
                    row,
                },
            );

            // Reload selection pane if the selected device state changed
            if selected_key == Some(device_key) {
                if changed {
                    let k = device_key;
                    let s = state.clone();
                    spawn_local(async move {
                        load_selection(&s, Some(k)).await;
                    });
                } else if serial_updated && !in_conflict {
                    state.borrow_mut().selected_serial = serial;
                    populate_firmware_options(state, false);
                }
            }

            update_id_conflict_serials(state);
        } else {
            // Create new row
            let device_key_str = device_key.pretty_str();
            let key_id = format!("device-key-select-{}", device_key_str.replace(':', "-"));
            let device_row = doc.create_element("tr").unwrap();

            let radio = doc.create_element("input").unwrap();
            let radio_input = radio.clone().dyn_into::<HtmlInputElement>().unwrap();
            radio_input.set_attribute("type", "radio").unwrap();
            radio_input.set_value(&device_key_str);
            radio_input.set_name("device-key-select");
            radio_input.set_id(&key_id);

            let selector_label = doc.create_element("label").unwrap();
            selector_label.set_attribute("for", &key_id).unwrap();
            selector_label.set_class_name("device-list-label");
            selector_label.append_child(&radio).unwrap();
            device_row
                .append_child(&wrap_in("td", &selector_label))
                .unwrap();

            let make_label = |text: &str, extra_class: &str| {
                let lbl = doc.create_element("label").unwrap();
                lbl.set_attribute("for", &key_id).unwrap();
                lbl.set_class_name(&format!("device-list-label {}", extra_class));
                lbl.clone()
                    .dyn_into::<HtmlElement>()
                    .unwrap()
                    .set_inner_text(text);
                lbl
            };

            let id_lbl = make_label(&device_key.dev_id.to_string(), "");
            device_row.append_child(&wrap_in("td", &id_lbl)).unwrap();
            let class_lbl = make_label(&device_key.dev_type.to_string(), "device-class");
            device_row.append_child(&wrap_in("td", &class_lbl)).unwrap();
            let name_lbl = make_label(&device_type.name(), "device-name");
            device_row.append_child(&wrap_in("td", &name_lbl)).unwrap();

            table_body.append_child(&device_row).unwrap();
            state.borrow_mut().devices.insert(
                device_key,
                DeviceRow {
                    device_type,
                    serial,
                    row: device_row,
                },
            );

            // Attach change listener
            let s = state.clone();
            let k = device_key.clone();
            let cb = Closure::wrap(Box::new(move || {
                if document()
                    .get_element_by_id(&format!(
                        "device-key-select-{}",
                        device_key_str.replace(':', "-")
                    ))
                    .and_then(|e| e.dyn_into::<HtmlInputElement>().ok())
                    .map_or(false, |i| i.checked())
                {
                    let s2 = s.clone();
                    let k2 = k.clone();
                    spawn_local(async move {
                        load_selection(&s2, Some(k2)).await;
                    });
                }
            }) as Box<dyn Fn()>);
            radio_input
                .add_event_listener_with_callback("change", cb.as_ref().unchecked_ref())
                .unwrap();
            cb.forget();
        }
    }

    // Remove rows for devices no longer on bus
    let mut clear_selection = false;
    {
        let mut st = state.borrow_mut();
        let selected = st.selected_device_key.clone();
        for (dev_key, device_row) in st
            .devices
            .extract_if(|dev_key, _| !extant_devices.contains(dev_key))
        {
            clear_selection |= selected == Some(dev_key);
            device_row.row.remove();
        }
    }

    let state = state.clone();
    if clear_selection {
        state.borrow_mut().selected_device_key = None;
        spawn_local(async move {
            load_selection(&state, None).await;
        });
    }
}

// ---------------------------------------------------------------------------
// Bus activation / renumeration
// ---------------------------------------------------------------------------

async fn activate_bus(state: &Rc<RefCell<AppState>>) {
    load_selection(state, None).await;

    // Remove all existing rows
    state.borrow_mut().clear_devices();

    let bus_value = document()
        .get_element_by_id("bus-select")
        .unwrap()
        .dyn_into::<HtmlSelectElement>()
        .unwrap()
        .value();

    if bus_value.is_empty() {
        stop_poller(state);
        set_button_disabled("renumerate-button", true);
        return;
    }

    fetch_ok(&format!("/sessions/open/{}", bus_value)).await;
    fetch_ok(&format!("/sessions/{}/enumerate", bus_value)).await;
    set_button_disabled("renumerate-button", false);
    start_poller(state);
}

async fn renumerate(state: &Rc<RefCell<AppState>>) {
    let bus_value = get_element_by_id::<HtmlSelectElement>("bus-select").value();
    if bus_value.is_empty() {
        return;
    }
    fetch_ok(&format!("/sessions/{}/devices/clear", bus_value)).await;
    activate_bus(state).await;
}

fn start_poller(state: &Rc<RefCell<AppState>>) {
    if state.borrow().poller_interval.is_some() {
        return;
    }
    let s = state.clone();
    let cb = Closure::wrap(Box::new(move || {
        let s2 = s.clone();
        spawn_local(async move { poll(&s2).await });
    }) as Box<dyn Fn()>);
    let handle = window()
        .set_interval_with_callback_and_timeout_and_arguments_0(cb.as_ref().unchecked_ref(), 250)
        .unwrap();
    let mut st = state.borrow_mut();
    st.poller_interval = Some(handle);
    st.poller_closure = Some(cb);
}

fn stop_poller(state: &Rc<RefCell<AppState>>) {
    let mut st = state.borrow_mut();
    if let Some(handle) = st.poller_interval.take() {
        window().clear_interval_with_handle(handle);
    }
    st.poller_closure = None;
}

// ---------------------------------------------------------------------------
// Device actions
// ---------------------------------------------------------------------------

async fn set_device_id(state: &Rc<RefCell<AppState>>) {
    let (bus, key) = {
        let st = state.borrow();
        let Some(key) = &st.selected_device_key else {
            return;
        };
        if !st.devices.contains_key(key) {
            return;
        };
        let bus = get_element_by_id::<HtmlSelectElement>("bus-select").value();
        (bus, key.clone())
    };

    let new_id_val = get_element_by_id::<HtmlInputElement>("can-id-input").value();
    let Ok(new_id) = new_id_val.parse::<u8>() else {
        return;
    };
    if new_id > 63 {
        set_display("#can-id-would-conflict", "block");
        set_text_content(
            "#can-id-would-conflict",
            "Error: Device ID must be between 0 and 63.",
        );
        return;
    }
    set_text_content(
        "#can-id-would-conflict",
        "Error: There is already a device with this ID + device class combo.",
    );

    // Conflict check
    let conflict = state
        .borrow()
        .devices
        .iter()
        .any(|(k, _)| k.dev_type == key.dev_type && k.dev_id == new_id);

    if conflict {
        set_display("#can-id-would-conflict", "block");
        return;
    }
    set_display("#can-id-would-conflict", "none");

    let url = format!(
        "/sessions/{bus}/devices/{:08x}/set_id?id={new_id}",
        key.id().as_u32(),
    );
    fetch_ok(&url).await;
    load_selection(state, None).await;
}

async fn set_blink(state: &Rc<RefCell<AppState>>, on: bool) {
    let (bus_value, full_id_hex) = resolve_selected(state);
    let Some(full_id_hex) = full_id_hex else {
        return;
    };
    let url = format!(
        "/sessions/{}/devices/{}/blink?r={}",
        bus_value,
        full_id_hex,
        u8::from(on)
    );
    let success = fetch_ok(&url).await;
    queue_re_hide("#device-blink-status", 1000);
    set_text_content(
        "#device-blink-status",
        if success {
            "Success"
        } else {
            "Failed to set blink"
        },
    );
}

async fn set_name(state: &Rc<RefCell<AppState>>) {
    let (bus_value, full_id_hex) = resolve_selected(state);
    let Some(full_id_hex) = full_id_hex else {
        return;
    };
    let name = document()
        .get_element_by_id("device-name-setting")
        .unwrap()
        .dyn_into::<HtmlInputElement>()
        .unwrap()
        .value();
    let url = format!(
        "/sessions/{}/devices/{}/set_name?name={}&wait=50",
        bus_value,
        full_id_hex,
        js_sys::encode_uri_component(&name)
    );
    let success = fetch_ok(&url).await;
    refresh_settings(
        state,
        Some(if success {
            "Set name successfully"
        } else {
            "Failed to set name"
        }),
    )
    .await;
}

async fn reboot_firmware(state: &Rc<RefCell<AppState>>) {
    let (bus_value, full_id_hex) = resolve_selected(state);
    let Some(full_id_hex) = full_id_hex else {
        return;
    };
    fetch_ok(&format!(
        "/sessions/{}/devices/{}/reboot",
        bus_value, full_id_hex
    ))
    .await;
    load_selection(state, None).await;
}

async fn start_ota(state: &Rc<RefCell<AppState>>) {
    let (bus_value, full_id_hex) = resolve_selected(state);
    let Some(full_id_hex) = full_id_hex else {
        return;
    };

    let selected_fw = get_element_by_id::<HtmlSelectElement>("ota-firmware-select").value();
    match selected_fw.as_str() {
        FW_SELECT_IDLE => {
            set_text_content("#ota-status", "No firmware selected!");
            return;
        }
        FW_SELECT_MANUAL => {
            let file_input = get_element_by_id::<HtmlInputElement>("ota-upload");
            let files = file_input.files().unwrap();
            let Some(file) = files.item(0) else {
                set_text_content("#ota-status", "No update file selected!");
                return;
            };

            let url = format!("/ota/{}/{}/start", bus_value, full_id_hex);
            if let Err(e) = post_file(&url, &file).await {
                set_text_content("#ota-status", &format!("Failed to start update: {e:?}"));
                return;
            }
        }
        other => {
            let Some(fw_path) = other.strip_prefix(FW_SELECT_PREFIX) else {
                set_text_content("#ota-status", "Invalid firmware selection!");
                return;
            };
            let url = format!(
                "/ota/{}/{}/start_with?firmware={}",
                bus_value,
                full_id_hex,
                js_sys::encode_uri_component(fw_path)
            );
            match fetch_response(&url).await {
                Ok(resp) if resp.ok() => {}
                Ok(resp) => {
                    let status = resp.status();
                    log_http_error(&url, &resp).await;
                    set_text_content(
                        "#ota-status",
                        &format!("Failed to start update: HTTP {status}"),
                    );
                    return;
                }
                Err(_) => {
                    set_text_content("#ota-status", "Failed to start update: network error");
                    return;
                }
            }
        }
    }

    set_text_content("#ota-status", "Starting firmware update");
    poll_ota(state).await;
}

async fn abort_ota(state: &Rc<RefCell<AppState>>) {
    let (bus_value, full_id_hex) = resolve_selected(state);
    let Some(full_id_hex) = full_id_hex else {
        return;
    };
    fetch_ok(&format!("/ota/{}/{}/abort", bus_value, full_id_hex)).await;
    set_text_content("#ota-status", "Abort sent");
    poll_ota(state).await;
}

async fn arbitrate_serial(state: &Rc<RefCell<AppState>>) {
    let (bus_value, full_id_hex) = resolve_selected(state);
    let Some(full_id_hex) = full_id_hex else {
        return;
    };
    let Some(selected) = qs_opt("input[name='arb-id-select']:checked")
        .map(|el| el.dyn_into::<HtmlInputElement>().unwrap().value())
    else {
        return;
    };
    fetch_ok(&format!(
        "/sessions/{}/devices/{}/arbitrate?serial={}",
        bus_value, full_id_hex, selected
    ))
    .await;
}

fn resolve_selected(state: &Rc<RefCell<AppState>>) -> (String, Option<String>) {
    let st = state.borrow();
    let bus_value = get_element_by_id::<HtmlSelectElement>("bus-select").value();
    let full_id = st.selected_device_hex();
    (bus_value, full_id)
}

// ---------------------------------------------------------------------------
// Bus opening
// ---------------------------------------------------------------------------

const SYSTEMCORE_BUS_COUNT: usize = 5;
const MOTIONCORE_BUS_COUNT: usize = 20;

fn sync_bus_open_controls() {
    let mode = get_element_by_id::<HtmlSelectElement>("bus-open-option").value();
    let select = get_element_by_id::<HtmlSelectElement>("bus-open-select");
    let manual = get_element_by_id::<HtmlInputElement>("manual-bus-param");

    clear_bus_open_error();

    if mode == "manual" {
        select.style().set_property("display", "none").unwrap();
        manual
            .style()
            .set_property("display", "inline-block")
            .unwrap();
        return;
    }

    manual.style().set_property("display", "none").unwrap();
    select
        .style()
        .set_property("display", "inline-block")
        .unwrap();

    if mode == "available" {
        select.set_inner_html("");
        append_bus_open_option("", "Detecting buses...");
        spawn_local(populate_available_buses());
        return;
    }

    let (prefix, letter, count) = if mode == "motioncore" {
        ("can_d", "D", MOTIONCORE_BUS_COUNT)
    } else {
        ("can_s", "S", SYSTEMCORE_BUS_COUNT)
    };

    select.set_inner_html("");
    for index in 0..count {
        let value = format!("socketcan:{prefix}{index}");
        append_bus_open_option(&value, &format!("CAN {letter}{index}"));
    }
}

fn append_bus_open_option(value: &str, text: &str) {
    let option = document()
        .create_element("option")
        .unwrap()
        .dyn_into::<HtmlOptionElement>()
        .unwrap();
    option.set_value(value);
    option.set_text(text);
    get_element_by_id::<HtmlSelectElement>("bus-open-select")
        .append_child(&option)
        .unwrap();
}

async fn populate_available_buses() {
    let buses = match fetch_text("/buses/available").await {
        Ok(text) => match serde_json::from_str::<Vec<String>>(&text) {
            Ok(buses) => buses,
            Err(e) => {
                show_bus_open_error(&format!("Invalid /buses/available response: {e}"));
                return;
            }
        },
        Err(_) => {
            show_bus_open_error("Could not list available buses.");
            return;
        }
    };

    // The user may have changed the mode while the request was in flight.
    if get_element_by_id::<HtmlSelectElement>("bus-open-option").value() != "available" {
        return;
    }

    get_element_by_id::<HtmlSelectElement>("bus-open-select").set_inner_html("");
    if buses.is_empty() {
        append_bus_open_option("", "No buses detected");
        return;
    }

    for bus in buses {
        append_bus_open_option(&bus, &bus);
    }
}

fn clear_bus_open_error() {
    set_display("#bus-open-error", "none");
    set_text_content("#bus-open-error", "");
}

fn show_bus_open_error(message: &str) {
    set_text_content("#bus-open-error", message);
    set_display("#bus-open-error", "block");
}

fn update_bus_open_visibility() {
    if get_element_by_id::<HtmlSelectElement>("bus-select")
        .value()
        .is_empty()
    {
        set_display("#bus-open-controls", "block");
    } else {
        set_display("#bus-open-controls", "none");
        clear_bus_open_error();
    }
}

async fn open_bus(state: &Rc<RefCell<AppState>>) {
    clear_bus_open_error();

    let mode = get_element_by_id::<HtmlSelectElement>("bus-open-option").value();
    let params = if mode == "manual" {
        get_element_by_id::<HtmlInputElement>("manual-bus-param").value()
    } else {
        get_element_by_id::<HtmlSelectElement>("bus-open-select").value()
    };
    let params = params.trim().to_string();
    if params.is_empty() {
        show_bus_open_error("Enter a bus string.");
        return;
    }

    let url = format!(
        "/buses/open?params={}",
        js_sys::encode_uri_component(&params)
    );
    let resp = match fetch_response(&url).await {
        Ok(resp) => resp,
        Err(_) => {
            show_bus_open_error("Could not reach ReduxFIFO.");
            return;
        }
    };
    let text = match JsFuture::from(resp.text().unwrap()).await {
        Ok(text) => text.as_string().unwrap_or_default(),
        Err(_) => {
            show_bus_open_error("Could not read the response.");
            return;
        }
    };

    if !resp.ok() {
        let message = serde_json::from_str::<FIFOCoreError>(&text)
            .map(|err| format!("{} (error {})", err.reason, err.error_id))
            .unwrap_or_else(|_| text.trim().to_string());
        show_bus_open_error(&format!("Could not open {params}: {message}"));
        return;
    }

    let opened = match serde_json::from_str::<BusOpenSuccess>(&text) {
        Ok(opened) => opened,
        Err(e) => {
            show_bus_open_error(&format!("Invalid /buses/open response: {e}"));
            return;
        }
    };

    populate_buses(state).await;

    let bus_select = get_element_by_id::<HtmlSelectElement>("bus-select");
    let id = opened.id.to_string();
    bus_select.set_value(&id);
    if bus_select.value() != id {
        let option = document()
            .create_element("option")
            .unwrap()
            .dyn_into::<HtmlOptionElement>()
            .unwrap();
        option.set_value(&id);
        option.set_text(&format!("{}: {}", opened.id, opened.params));
        bus_select.append_child(&option).unwrap();
        bus_select.set_value(&id);
    }

    update_bus_open_visibility();
    activate_bus(state).await;
}

// ---------------------------------------------------------------------------
// Bus list population
// ---------------------------------------------------------------------------

async fn populate_buses(state: &Rc<RefCell<AppState>>) {
    load_selection(state, None).await;

    let bus_select = get_element_by_id::<HtmlSelectElement>("bus-select");

    match fetch_text("/buses").await {
        Ok(buses_text) => {
            // update the version
            let version = fetch_text("/version").await.unwrap_or_default();
            set_display("#disconnected-banner", "none");
            set_inner_text("#version", &format!("v{}", version));

            bus_select.set_inner_html("");

            let no_opt = document()
                .create_element("option")
                .unwrap()
                .dyn_into::<HtmlOptionElement>()
                .unwrap();
            no_opt.set_value("");
            no_opt.set_text("--No bus selected--");
            bus_select.append_child(&no_opt).unwrap();

            if let Ok(bus_list) = serde_json::from_str::<ListBuses>(&buses_text) {
                for bus in bus_list.buses {
                    let opt = document()
                        .create_element("option")
                        .unwrap()
                        .dyn_into::<HtmlOptionElement>()
                        .unwrap();
                    opt.set_value(&bus.id.to_string());
                    opt.set_text(&format!("{}: {}", bus.id, bus.params));
                    bus_select.append_child(&opt).unwrap();
                }
            }
            if !state.borrow().fw_manifest_loaded {
                fetch_firmware_manifest(state).await;
            }
        }
        Err(_) => {
            set_display("#disconnected-banner", "block");
        }
    }

    update_bus_open_visibility();
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

#[wasm_bindgen(start)]
pub fn start() {
    let state: Rc<RefCell<AppState>> = Rc::new(RefCell::new(AppState::default()));

    // Bus select
    {
        let s = state.clone();
        let cb = Closure::wrap(Box::new(move || {
            update_bus_open_visibility();
            let s = s.clone();
            spawn_local(async move { activate_bus(&s).await });
        }) as Box<dyn Fn()>);
        document()
            .get_element_by_id("bus-select")
            .unwrap()
            .add_event_listener_with_callback("change", cb.as_ref().unchecked_ref())
            .unwrap();
        cb.forget();
    }

    // Bus open controls
    {
        let cb = Closure::wrap(Box::new(sync_bus_open_controls) as Box<dyn Fn()>);
        document()
            .get_element_by_id("bus-open-option")
            .unwrap()
            .add_event_listener_with_callback("change", cb.as_ref().unchecked_ref())
            .unwrap();
        cb.forget();
    }
    attach_click_async("open-bus", &state, |s| {
        Box::pin(async move { open_bus(&s).await })
    });
    sync_bus_open_controls();
    update_bus_open_visibility();
    clear_bus_open_error();

    // Firmware select
    {
        let cb = Closure::wrap(Box::new(sync_ota_upload_visibility) as Box<dyn Fn()>);
        document()
            .get_element_by_id("ota-firmware-select")
            .unwrap()
            .add_event_listener_with_callback("change", cb.as_ref().unchecked_ref())
            .unwrap();
        cb.forget();
    }
    sync_ota_upload_visibility();

    // Button: renumerate
    attach_click_async("renumerate-button", &state, |s| {
        Box::pin(async move { renumerate(&s).await })
    });
    // Button: change CAN id
    attach_click_async("can-id-submit", &state, |s| {
        Box::pin(async move { set_device_id(&s).await })
    });
    // Button: blink on
    attach_click_async("blink-start", &state, |s| {
        Box::pin(async move { set_blink(&s, true).await })
    });
    // Button: blink off
    attach_click_async("blink-stop", &state, |s| {
        Box::pin(async move { set_blink(&s, false).await })
    });
    // Button: refresh settings
    attach_click_async("refresh-settings", &state, |s| {
        Box::pin(async move { refresh_settings(&s, Some("Refreshed settings")).await })
    });
    // Button: set device name
    attach_click_async("set-name-setting", &state, |s| {
        Box::pin(async move { set_name(&s).await })
    });
    // Button: reboot
    attach_click_async("reboot-firmware", &state, |s| {
        Box::pin(async move { reboot_firmware(&s).await })
    });
    // Button: start OTA
    attach_click_async("start-ota", &state, |s| {
        Box::pin(async move { start_ota(&s).await })
    });
    // Button: abort OTA
    attach_click_async("stop-ota", &state, |s| {
        Box::pin(async move { abort_ota(&s).await })
    });
    // Button: arbitrate serial
    attach_click_async("arb-id-submit", &state, |s| {
        Box::pin(async move { arbitrate_serial(&s).await })
    });

    let s = state.clone();
    spawn_local(async move { populate_buses(&s).await });
}

fn attach_click_async<F>(
    id: &str,
    state: &Rc<RefCell<AppState>>,
    f: impl Fn(Rc<RefCell<AppState>>) -> F + 'static,
) where
    F: std::future::Future<Output = ()> + 'static,
{
    let s = state.clone();
    let cb = Closure::wrap(Box::new(move || {
        let fut = f(s.clone());
        spawn_local(fut);
    }) as Box<dyn Fn()>);
    document()
        .get_element_by_id(id)
        .unwrap()
        .add_event_listener_with_callback("click", cb.as_ref().unchecked_ref())
        .unwrap();
    cb.forget();
}
