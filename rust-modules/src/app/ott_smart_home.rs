//! Native Smart Home settings page backed by the scoped OTT Home gateway API.
use super::*;
use ott_net::net::{self, origin::Origin};

pub(super) const PAGE: &str = "smart-home";
const OPEN: &str = "smart-home.open";
const ADDRESS: &str = "smart-home.address";
const KEY: &str = "smart-home.key";
const REFRESH: &str = "smart-home.refresh";
const DISCONNECT: &str = "smart-home.disconnect";
const CONTROL: &str = "smart-home.control:";
const UNAVAILABLE: &str = "Smart Home is unavailable in the current context.";
const REQUEST_PENDING: &str = "A Smart Home request is already in progress.";
const MAX_REPLY: usize = 96 * 1024;
const FRESH_MS: u64 = 30_000;

#[derive(Deserialize)]
struct Reading {
    id: String,
    label: String,
    state: String,
    unit: String,
}

#[derive(Deserialize)]
struct Control {
    id: String,
    label: String,
}

#[derive(Deserialize)]
struct Snapshot {
    version: u32,
    available: bool,
    entities: Vec<Reading>,
    actions: Vec<Control>,
    apps: Vec<Control>,
}

impl Snapshot {
    fn from_reply(body: &[u8]) -> Result<Self, &'static str> {
        let invalid = "Invalid Smart Home response from the gateway.";
        let snapshot: Self = serde_json::from_slice(body).map_err(|_| invalid)?;
        if snapshot.version != 1
            || snapshot.entities.len() > 32
            || snapshot.actions.len() > 16
            || snapshot.apps.len() > 16
        {
            return Err(invalid);
        }
        if !snapshot.available {
            return Err("Home Assistant is unavailable through the gateway.");
        }
        let mut ids = std::collections::HashSet::new();
        for (id, label) in snapshot
            .entities
            .iter()
            .map(|row| (&row.id, &row.label))
            .chain(snapshot.controls().map(|row| (&row.id, &row.label)))
        {
            if id.is_empty()
                || id.len() > 64
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
                || !ids.insert(id)
                || label.trim().is_empty()
                || label.len() > 512
                || label.chars().any(char::is_control)
            {
                return Err(invalid);
            }
        }
        Ok(snapshot)
    }

    fn controls(&self) -> impl Iterator<Item = &Control> {
        self.actions.iter().chain(self.apps.iter())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Owner {
    screen: InstanceId,
    generation: u64,
    navigation: u64,
}

enum Reply {
    Snapshot(Snapshot),
    Requested,
    Failed(&'static str),
}

struct Flight {
    owner: Owner,
    cancelled: Arc<AtomicBool>,
    reply: Receiver<Reply>,
    control: bool,
}

struct Ready {
    snapshot: Snapshot,
    owner: Owner,
    received: u64,
    revision: u64,
}

#[derive(Default)]
pub(super) struct State {
    origin: Option<String>,
    key: Option<Arc<str>>,
    flight: Option<Flight>,
    ready: Option<Ready>,
    revision: u64,
    status: &'static str,
}

impl State {
    fn retire(&mut self) {
        if let Some(flight) = &self.flight {
            flight.cancelled.store(true, Ordering::Release);
        }
        self.ready = None;
        self.status = "";
    }

    fn current(&self, now: u64) -> Option<&Ready> {
        self.ready
            .as_ref()
            .filter(|ready| now.saturating_sub(ready.received) < FRESH_MS)
    }

    fn begin(&mut self, owner: Owner, action: Option<String>) -> Result<(), &'static str> {
        if self.flight.is_some() {
            return Err(REQUEST_PENDING);
        }
        let (Some(origin), Some(key)) = (self.origin.clone(), self.key.clone()) else {
            return Err("Enter the gateway HTTPS address and client access key first.");
        };
        let control = action.is_some();
        let (send, reply) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = cancelled.clone();
        if !ott_base::task::spawn_small("OTT Home gateway", move || {
            if !worker_cancelled.load(Ordering::Acquire) {
                let result = request(&origin, &key, action.as_deref());
                let _ = send.try_send(result);
            }
        }) {
            return Err("Could not start the Smart Home request.");
        }
        self.flight = Some(Flight {
            owner,
            cancelled,
            reply,
            control,
        });
        self.status = if control {
            "Sending action…"
        } else {
            "Reading home status…"
        };
        Ok(())
    }

    fn poll(&mut self, owner: Option<Owner>) -> Option<Reply> {
        let flight = self.flight.as_ref()?;
        if Some(flight.owner) != owner {
            flight.cancelled.store(true, Ordering::Release);
        }
        let result = match flight.reply.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Reply::Failed(network_error(flight.control)),
        };
        #[allow(clippy::expect_used)] // proven above
        let flight = self.flight.take().expect("ready Smart Home reply");
        if flight.cancelled.load(Ordering::Acquire) {
            return None;
        }
        Some(result)
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.retire();
    }
}

fn network_error(control: bool) -> &'static str {
    if control {
        "Action outcome unknown. Check your device before trying again."
    } else {
        "Could not reach the Smart Home gateway."
    }
}

fn request(origin: &str, key: &str, action: Option<&str>) -> Reply {
    let mut headers = vec![format!("Authorization: Bearer {key}")];
    let (route, method, body) = match action {
        Some(id) => {
            headers.push("Content-Type: application/json".into());
            ("/api/action", "POST", Some(json!({ "id": id }).to_string()))
        }
        None => ("/api/home", "GET", None),
    };
    let Some(response) = net::request_strict_https(
        &format!("{origin}{route}"),
        &headers,
        method,
        body.as_deref().map(str::as_bytes),
        net::Timeouts {
            connect_s: 3,
            total_s: 8,
            ..net::API
        },
        if action.is_some() { 1024 } else { MAX_REPLY },
    ) else {
        return Reply::Failed(network_error(action.is_some()));
    };
    match response.status {
        401 | 403 => Reply::Failed("The gateway rejected the client access key."),
        409 => Reply::Failed(
            "The gateway is handling another action. Refresh status before trying again.",
        ),
        200 if action.is_none() => {
            Snapshot::from_reply(&response.body).map_or_else(Reply::Failed, Reply::Snapshot)
        }
        200 if serde_json::from_slice::<Value>(&response.body)
            .is_ok_and(|value| value["version"] == 1 && value["status"] == "requested") =>
        {
            Reply::Requested
        }
        _ if action.is_some() => Reply::Failed(network_error(true)),
        _ => Reply::Failed("Smart Home is unavailable through the gateway."),
    }
}

fn https_origin(text: &str) -> Option<String> {
    let authority = text.trim().strip_prefix("https://")?;
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    if authority.len() > 256
        || authority.is_empty()
        || !authority
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))
    {
        return None;
    }
    let expected = format!("https://{authority}");
    let origin = Origin::parse_connection(&expected, 443)?;
    // Round-tripping excludes malformed bracket suffixes, ignored URL fields
    // and alternative spellings that the transport could interpret differently.
    let expected = expected.to_ascii_lowercase();
    let base = origin.base().to_ascii_lowercase();
    if base != expected && !(origin.port() == 443 && base == format!("{expected}:443")) {
        return None;
    }
    Some(base)
}

fn valid_key(text: &str) -> bool {
    (32..=256).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn owner(runtime: &Runtime, app: &App) -> Option<Owner> {
    let screen = runtime.reply?;
    (runtime.loaded
        && !runtime.saving
        && app.running
        && playback_allowed(app)
        && !app.pages.nav.suspended
        && !app.pages.has_pending_navigation()
        && !app.pages.has_pending_surface_navigation()
        && current_ui_owner(app) == Some(screen)
        && input_policy::replace_source(runtime).is_ok())
    .then_some(Owner {
        screen,
        generation: runtime.generation,
        navigation: runtime.navigation_epoch,
    })
}

fn row(id: &str, title: &str, detail: &str, action: OttAction, enabled: bool) -> OttRow {
    let mut row = ui_projection::row(id.into(), title.into(), detail.into(), action, false);
    row.enabled = enabled;
    row
}

fn button(id: &str, title: &str, detail: &str, enabled: bool) -> OttRow {
    row(
        id,
        title,
        detail,
        OttAction::EditSetting(id.into()),
        enabled,
    )
}

pub(super) fn entry(runtime: &Runtime) -> OttRow {
    button(
        OPEN,
        "Smart Home",
        "View home status and controls",
        runtime.loaded && !runtime.saving && input_policy::replace_source(runtime).is_ok(),
    )
}

pub(super) fn view(runtime: &Runtime) -> Option<OttView> {
    if runtime.page != PAGE {
        return None;
    }
    let state = &runtime.smart_home;
    let busy = state
        .flight
        .as_ref()
        .is_some_and(|flight| !flight.cancelled.load(Ordering::Acquire));
    let configured = state.origin.is_some() && state.key.is_some();
    let ready = state.current(runtime.now_ms());
    let mut rows = Vec::new();
    if let Some(ready) = ready {
        for reading in &ready.snapshot.entities {
            let value = match reading.state.as_str() {
                "unknown" | "unavailable" | "" => "Unavailable".into(),
                value => {
                    let value: String = value
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(256)
                        .collect();
                    let unit: String = reading
                        .unit
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(32)
                        .collect();
                    if unit.is_empty() {
                        value
                    } else {
                        format!("{value} {unit}")
                    }
                }
            };
            rows.push(row(
                &format!("smart-home.reading:{}", reading.id),
                &reading.label,
                &value,
                OttAction::Back,
                false,
            ));
        }
        for control in ready.snapshot.controls() {
            let id = format!("{CONTROL}{}", control.id);
            rows.push(row(
                &id,
                &control.label,
                "",
                OttAction::EditSetting(format!("{CONTROL}{}:{}", ready.revision, control.id)),
                !busy,
            ));
        }
    }
    if configured {
        rows.push(button(
            REFRESH,
            "Refresh home status",
            "",
            state.flight.is_none(),
        ));
    }
    rows.push(button(
        ADDRESS,
        "Gateway HTTPS address",
        state.origin.as_deref().unwrap_or("Required"),
        true,
    ));
    rows.push(button(
        KEY,
        "Gateway client access key",
        if state.key.is_some() {
            "Set for this session"
        } else {
            "Required"
        },
        state.origin.is_some(),
    ));
    if state.key.is_some() {
        rows.push(button(
            DISCONNECT,
            "Disconnect",
            "Forget the client access key",
            true,
        ));
    }
    let mut companion = home_integration::entry(runtime);
    companion.title = "Open OTT Home companion".into();
    rows.push(companion);
    rows.push(row(
        "smart-home.back",
        "Back to Settings",
        "",
        OttAction::Back,
        true,
    ));
    let description = if !configured {
        "Connect to your OTT Home gateway."
    } else if ready.is_none() && !busy {
        "Refresh to load current home readings and controls."
    } else if ready.is_some_and(|ready| {
        ready.snapshot.entities.is_empty() && ready.snapshot.controls().next().is_none()
    }) {
        "Add readings or controls to the OTT Home gateway configuration."
    } else {
        ""
    };
    Some(OttView {
        page_id: PAGE.into(),
        revision: runtime.revision,
        title: "Smart Home".into(),
        description: description.into(),
        status: if runtime.status.is_empty() {
            state.status.into()
        } else {
            runtime.status.clone()
        },
        status_working: busy,
        rows,
        ..Default::default()
    })
}

pub(super) fn presentation_action(runtime: &Runtime, action: &OttAction) -> bool {
    matches!(action, OttAction::EditSetting(key) if key.starts_with("smart-home."))
        || (runtime.page == PAGE
            && matches!(
                action,
                OttAction::Back | OttAction::SubmitSetting { .. } | OttAction::CancelSetting { .. }
            ))
}

pub(super) fn action(
    runtime: &mut Runtime,
    app: &mut App,
    action: &OttAction,
) -> Option<Result<(), &'static str>> {
    if runtime.page == PAGE && matches!(action, OttAction::Back) {
        runtime.page = "settings";
        runtime.settings_focus = Some(OPEN);
        runtime.status.clear();
        return Some(Ok(()));
    }
    let OttAction::EditSetting(key) = action else {
        return None;
    };
    if !key.starts_with("smart-home.") {
        return None;
    }
    Some((|| {
        let owner = owner(runtime, app).ok_or(UNAVAILABLE)?;
        if key == OPEN && runtime.page == "settings" {
            settings_groups::cancel(runtime);
            runtime.smart_home.retire();
            runtime.page = PAGE;
            runtime.status.clear();
            if runtime.smart_home.key.is_some() {
                let state = &mut runtime.smart_home;
                if let Err(error) = state.begin(owner, None) {
                    state.status = error;
                }
            }
            return Ok(());
        }
        if runtime.page != PAGE {
            return Err(UNAVAILABLE);
        }
        runtime.status.clear();
        if matches!(key.as_str(), ADDRESS | KEY) {
            let secret = key == KEY;
            if secret && runtime.smart_home.origin.is_none() {
                return Err("Enter the gateway address first.");
            }
            return runtime.open_setting_editor(
                app,
                OttEditor {
                    kind: ott_screens::ott::OttEditorKind::Setting,
                    session: 0,
                    key: key.clone(),
                    secret,
                    title: if secret {
                        "Gateway client access key"
                    } else {
                        "Gateway HTTPS address"
                    }
                    .into(),
                    value: if secret {
                        String::new()
                    } else {
                        runtime.smart_home.origin.clone().unwrap_or_default()
                    },
                    limit: 256,
                    text_policy: OttTextPolicy::Literal,
                },
            );
        }
        match key.as_str() {
            REFRESH => runtime.smart_home.begin(owner, None),
            DISCONNECT => {
                runtime.smart_home.retire();
                runtime.smart_home.key = None;
                runtime.smart_home.status = "Disconnected.";
                Ok(())
            }
            _ => {
                let (revision, id) = key
                    .strip_prefix(CONTROL)
                    .and_then(|value| value.split_once(':'))
                    .ok_or(UNAVAILABLE)?;
                let changed = "Home status changed. Refresh before sending an action.";
                let ready = runtime
                    .smart_home
                    .current(runtime.now_ms())
                    .ok_or(changed)?;
                if ready.owner != owner
                    || revision.parse::<u64>().ok() != Some(ready.revision)
                    || !ready.snapshot.controls().any(|control| control.id == id)
                {
                    return Err(changed);
                }
                runtime.smart_home.begin(owner, Some(id.into()))
            }
        }
    })())
}

pub(super) fn submit(
    runtime: &mut Runtime,
    app: &App,
    key: &str,
    value: &str,
) -> Option<Result<bool, &'static str>> {
    if !matches!(key, ADDRESS | KEY) {
        return None;
    }
    Some((|| {
        let owner = owner(runtime, app)
            .filter(|_| runtime.page == PAGE)
            .ok_or(UNAVAILABLE)?;
        let state = &mut runtime.smart_home;
        if key == ADDRESS {
            let origin = https_origin(value)
                .ok_or("Enter a valid HTTPS origin, for example https://home.example.com.")?;
            if state.origin.as_ref() != Some(&origin) {
                state.retire();
                state.origin = Some(origin);
                state.key = None;
                state.status = "Gateway address set. Enter its client access key.";
            }
        } else {
            if !valid_key(value.trim()) {
                return Err("Enter the gateway client access key. It uses 32 to 256 letters, digits, underscores or hyphens.");
            }
            if state.origin.is_none() {
                return Err("Enter the gateway address first.");
            }
            if state.flight.is_some() {
                return Err(REQUEST_PENDING);
            }
            state.ready = None;
            state.key = Some(value.trim().into());
            if let Err(error) = state.begin(owner, None) {
                state.status = error;
            }
        }
        Ok(true)
    })())
}

pub(super) fn retire(runtime: &mut Runtime) {
    runtime.smart_home.retire();
}

pub(super) fn tick(runtime: &mut Runtime, app: &App) {
    if runtime.smart_home.flight.is_none() && runtime.smart_home.ready.is_none() {
        return;
    }
    let now = runtime.now_ms();
    let owner = if runtime.page == PAGE
        && menu_settings::guard(runtime, app, &OttAction::EditSetting(REFRESH.into())).is_ok()
        && runtime.require_parental(parental::Target::Settings).is_ok()
    {
        owner(runtime, app)
    } else {
        None
    };
    let state = &mut runtime.smart_home;
    let busy = state.flight.is_some();
    let ready = state.ready.is_some();
    let retired = state.flight.as_ref().is_some_and(|flight| {
        Some(flight.owner) != owner && !flight.cancelled.load(Ordering::Acquire)
    }) || state
        .ready
        .as_ref()
        .is_some_and(|ready| Some(ready.owner) != owner);
    if retired {
        state.retire();
    }
    if ready && state.current(now).is_none() && owner.is_some() {
        state.ready = None;
        if !busy {
            state.status = "Home status expired. Refresh to see current readings.";
        }
    }
    let result = state.poll(owner);
    let finished = result.is_some();
    match result {
        Some(Reply::Snapshot(snapshot)) => {
            if let Some(revision) = state.revision.checked_add(1) {
                state.revision = revision;
                #[allow(clippy::expect_used)] // a snapshot reply admits its owner
                let owner = owner.expect("admitted Smart Home reply");
                state.ready = Some(Ready {
                    received: now,
                    snapshot,
                    revision,
                    owner,
                });
                state.status = "Home connected";
            }
        }
        Some(Reply::Requested) => {
            state.ready = None;
            #[allow(clippy::expect_used)] // a requested reply admits its owner
            let owner = owner.expect("admitted Smart Home reply");
            state.status = if state
                .begin(owner, None)
                .is_ok()
            {
                "Action requested. Refreshing home status…"
            } else {
                "Action requested. Refresh status to check the result."
            };
        }
        Some(Reply::Failed(error)) => {
            state.ready = None;
            state.status = error;
        }
        None => {}
    }
    if retired || finished || busy != state.flight.is_some() || ready != state.ready.is_some() {
        runtime.changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &[u8] = br#"{
        "version":1,"available":true,
        "entities":[{"id":"heat","label":"Heating","state":"22","unit":"C"}],
        "actions":[{"id":"light","label":"Room light"}],
        "apps":[{"id":"hdmi","label":"HDMI 1","kind":"hdmi"}]
    }"#;

    #[test]
    fn connection_takes_an_https_origin_and_scoped_key() {
        assert_eq!(
            https_origin(" https://Home.Example/ ").as_deref(),
            Some("https://home.example:443")
        );
        assert_eq!(
            https_origin("https://home.example:8443").as_deref(),
            Some("https://home.example:8443")
        );
        assert_eq!(
            https_origin("https://[::1]").as_deref(),
            Some("https://[::1]:443")
        );
        for invalid in [
            "http://home.example",
            "https://home.example/api",
            "https://me@home",
            "https://home?query",
            "https://home#",
            "https://home:0",
            "https://home:65536",
            "https://[::1]foo:8443",
            "https://home\\path",
            "https://home//",
        ] {
            assert!(https_origin(invalid).is_none(), "{invalid}");
        }
        assert!(valid_key(&"Ab_1-".repeat(8)));
        assert!(!valid_key(&"abc.dec_xyz".repeat(8)));
        assert!(!valid_key(&"a".repeat(257)));
    }

    #[test]
    fn snapshot_is_bounded_and_controls_cannot_alias_other_rows() {
        let snapshot = Snapshot::from_reply(SAMPLE).unwrap();
        assert_eq!(snapshot.entities[0].label, "Heating");
        assert_eq!(
            snapshot
                .controls()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            ["light", "hdmi"]
        );
        let model: Value = serde_json::from_slice(SAMPLE).unwrap();
        for (key, value) in [
            ("version", json!(2)),
            ("available", json!(false)),
            ("actions", json!([{"id":"hdmi","label":"Duplicate"}])),
            ("apps", json!([{"id":"../outside","label":"Invalid"}])),
            ("entities", json!(vec![model["entities"][0].clone(); 33])),
        ] {
            let mut broken = model.clone();
            broken[key] = value;
            assert!(
                Snapshot::from_reply(broken.to_string().as_bytes()).is_err(),
                "{key}"
            );
        }
    }

    #[cfg(feature = "hostsim")]
    #[test]
    fn native_settings_back_retires_pending_home_result_without_switching_playback() {
        use ott_machine::machine::{MachineId, NavOp, Tick};
        use ott_screens::registry::AppArg;
        use ott_ui::containers::modal::Style;

        fn settle(app: &mut App) {
            for _ in 0..24 {
                app.loop_t += 16;
                bridge::frame(
                    &mut app.pages,
                    &mut app.bridge,
                    Tick {
                        ms: app.loop_t,
                        dt_us: 16_000,
                    },
                    Vec::new(),
                );
            }
        }
        let _serial = ott_base::testlock::serial();
        let mut app = crate::app::run::lifecycle_regression_tests::app();
        bridge::show_page(&mut app.pages, AppArg::Player);
        settle(&mut app);
        app.pages.nav.next_style = Style::PlayerPanel {
            survives_failure: true,
        };
        app.pages
            .request(MachineId::Nav, NavOp::Present(AppArg::Ott));
        settle(&mut app);
        app.running = true;
        let mut runtime =
            Runtime::unloaded(crate::app::ott_companion::Supervisor::inert_for_test());
        runtime.remote = Remote::disabled_for_test("dev_smart_home_fixture", "fixture");
        runtime.loaded = true;
        runtime.page = "settings";
        runtime.reply = current_ui_owner(&app);
        runtime.clock_sample = Some(
            ott_base::task::time::ClockSample::capture_main(app.adapters.player.mt()).unwrap(),
        );
        let player = app.pages.top_page().unwrap();
        let play_generation = runtime.play_generation;
        let profiles = serde_json::to_value(&runtime.saved.profiles).unwrap();
        super::super::handle_action(&mut runtime, &mut app, OttAction::EditSetting(OPEN.into()))
            .unwrap();
        assert_eq!(runtime.view().title, "Smart Home");
        assert_eq!(runtime.view().page_id, PAGE);
        let owner = owner(&runtime, &app).unwrap();
        runtime.smart_home.ready = Some(Ready {
            snapshot: Snapshot::from_reply(SAMPLE).unwrap(),
            owner,
            received: runtime.now_ms(),
            revision: 2,
        });
        assert_eq!(
            super::super::handle_action(
                &mut runtime,
                &mut app,
                OttAction::EditSetting(format!("{CONTROL}1:light"))
            )
            .unwrap_err(),
            "Home status changed. Refresh before sending an action."
        );
        assert!(runtime.smart_home.flight.is_none());
        let (send, reply) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        runtime.smart_home.flight = Some(Flight {
            owner,
            cancelled: cancelled.clone(),
            reply,
            control: false,
        });

        super::super::handle_action(&mut runtime, &mut app, OttAction::Back).unwrap();
        assert!(cancelled.load(Ordering::Acquire));
        assert!(send
            .try_send(Reply::Snapshot(Snapshot::from_reply(SAMPLE).unwrap()))
            .is_ok());
        tick(&mut runtime, &app);
        assert!(runtime.smart_home.ready.is_none() && runtime.smart_home.flight.is_none());
        assert_eq!(runtime.page, "settings");
        assert_eq!(runtime.view().selected_row.as_deref(), Some(OPEN));
        assert_eq!(runtime.play_generation, play_generation);
        assert_eq!(app.pages.top_page(), Some(player));
        assert_eq!(
            serde_json::to_value(&runtime.saved.profiles).unwrap(),
            profiles
        );
    }
}
