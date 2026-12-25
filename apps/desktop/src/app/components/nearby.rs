//! Nearby Send: the service in the app, the Settings page, device pairing,
//! offer prompts, the send picker and the transfer progress pill.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dfe_nearby::{
    Config, EstimateSource, Nearby, NearbyListener, NetStatus, Offer, Peer, SpeedResult,
    TransferResult, Visibility,
};
use gpui::{
    ClickEvent, Context, Div, FontWeight, ParentElement, Stateful, StatefulInteractiveElement,
    Styled, Task, div, prelude::*, px, rgb, rgba, uniform_list,
};

use crate::app::{AppPage, ExplorerApp};
use crate::state::format_bytes;
use crate::{icons, theme, ui};

/// "Everyone" lasts this long, then the crate falls back to paired devices.
const EVERYONE_MINUTES: u32 = 10;
/// An offer waits this long for an answer (the crate also stops waiting then).
const OFFER_LIFE: Duration = Duration::from_secs(180);

/// What the crate reports on its own threads, carried to the UI thread.
enum NearbyEvent {
    Peers(Vec<Peer>),
    Offer(Offer),
    Receiving(Offer),
    Progress(u64, u64, u64),
    Finished(u64, TransferResult),
    PairingCode(String, String),
    Paired(String, bool),
    Visibility(Visibility),
    Speed(String, SpeedResult),
    Status(NetStatus),
}

struct Listener(Arc<Mutex<Vec<NearbyEvent>>>);

impl NearbyListener for Listener {
    fn peers_changed(&self, peers: Vec<Peer>) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(NearbyEvent::Peers(peers));
    }
    fn offer(&self, offer: Offer) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(NearbyEvent::Offer(offer));
    }
    fn receiving(&self, offer: Offer) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(NearbyEvent::Receiving(offer));
    }
    fn progress(&self, transfer: u64, done: u64, total: u64) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(NearbyEvent::Progress(transfer, done, total));
    }
    fn finished(&self, transfer: u64, result: TransferResult) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(NearbyEvent::Finished(transfer, result));
    }
    fn pairing_code(&self, peer: String, code: String) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(NearbyEvent::PairingCode(peer, code));
    }
    fn paired(&self, peer: String, ok: bool) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(NearbyEvent::Paired(peer, ok));
    }
    fn visibility_changed(&self, visibility: Visibility) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(NearbyEvent::Visibility(visibility));
    }
    fn speed_measured(&self, peer: String, result: SpeedResult) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(NearbyEvent::Speed(peer, result));
    }
    fn status(&self, status: NetStatus) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(NearbyEvent::Status(status));
    }
}

struct TransferUi {
    label: String,
    done: u64,
    total: u64,
    active: bool,
    incoming: bool,
    from: String,
}

#[derive(Clone)]
struct PairPrompt {
    peer: String,
    name: String,
    code: String,
}

#[derive(Default)]
pub(crate) struct NearbyState {
    service: Option<Arc<Nearby>>,
    events: Arc<Mutex<Vec<NearbyEvent>>>,
    poll_task: Option<Task<()>>,
    peers: Vec<Peer>,
    trusted: Vec<Peer>,
    visibility: Option<Visibility>,
    problem: Option<String>,
    pending_offers: Vec<(Offer, Instant)>,
    pairing: Option<PairPrompt>,
    send_paths: Option<Vec<String>>,
    transfers: HashMap<u64, TransferUi>,
    measuring: Vec<String>,
    speeds: HashMap<String, SpeedResult>,
}

impl NearbyState {
    pub(crate) fn has_active_transfer(&self) -> bool {
        self.transfers.values().any(|t| t.active)
    }
    pub(crate) fn has_offer(&self) -> bool {
        !self.pending_offers.is_empty()
    }
    pub(crate) fn has_pairing(&self) -> bool {
        self.pairing.is_some()
    }
    pub(crate) fn has_send_picker(&self) -> bool {
        self.send_paths.is_some()
    }
}

impl ExplorerApp {
    /// Start the service at launch when the setting is on.
    pub(crate) fn start_nearby_if_enabled(&mut self, cx: &mut Context<Self>) {
        if self.settings.nearby_enabled {
            self.start_nearby(cx);
        }
    }

    fn nearby_inbox(&self) -> std::path::PathBuf {
        dfe_vfs::data_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("nearby")
            .join("inbox")
    }

    fn nearby_name(&self) -> String {
        let name = self.settings.nearby_name.trim();
        if !name.is_empty() {
            return name.to_string();
        }
        std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .or_else(|_| std::env::var("USER"))
            .unwrap_or_else(|_| "This PC".to_string())
    }

    pub(crate) fn start_nearby(&mut self, cx: &mut Context<Self>) {
        self.stop_nearby(cx);
        let Some(dir) = dfe_vfs::data_dir().map(|dir| dir.join("nearby")) else {
            self.nearby.problem = Some("No local data folder for Nearby Send".to_string());
            self.notice = Some("No local data folder for Nearby Send".to_string());
            cx.notify();
            return;
        };
        let inbox = dir.join("inbox");
        let _ = std::fs::create_dir_all(&inbox);
        let config = Config {
            name: self.nearby_name(),
            os: std::env::consts::OS.to_string(),
            state_dir: dir.to_string_lossy().to_string(),
            inbox: inbox.to_string_lossy().to_string(),
            auto_accept_trusted: self.settings.nearby_auto_accept,
            port: 0,
            discovery: true,
            everyone_minutes: EVERYONE_MINUTES,
            local_only: false,
        };
        let listener = Listener(self.nearby.events.clone());
        match Nearby::start(config, Arc::new(listener)) {
            Ok(service) => {
                self.nearby.peers = service.peers();
                self.nearby.trusted = service.trusted();
                self.nearby.visibility = Some(service.visibility());
                self.nearby.problem = None;
                self.nearby.service = Some(service);
                let visible = if self.page == AppPage::Settings {
                    Visibility::Everyone
                } else {
                    Visibility::Trusted
                };
                if let Some(service) = self.nearby.service.clone() {
                    service.set_visibility(visible);
                    self.nearby.visibility = Some(visible);
                }
                self.nearby.poll_task = Some(cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(120))
                            .await;
                        let keep = this
                            .update(cx, |this, cx| this.nearby_poll(cx))
                            .unwrap_or(false);
                        if !keep {
                            break;
                        }
                    }
                }));
            }
            Err(error) => {
                let message = format!("Nearby Send could not start: {error}");
                self.nearby.problem = Some(message.clone());
                self.notice = Some(message);
            }
        }
        cx.notify();
    }

    pub(crate) fn stop_nearby(&mut self, cx: &mut Context<Self>) {
        self.nearby.poll_task = None;
        if let Some(service) = self.nearby.service.take() {
            std::thread::spawn(move || service.stop());
        }
        self.nearby.peers.clear();
        self.nearby.trusted.clear();
        self.nearby.pending_offers.clear();
        self.nearby.pairing = None;
        self.nearby.transfers.clear();
        self.nearby.measuring.clear();
        self.nearby.speeds.clear();
        cx.notify();
    }

    pub(crate) fn set_nearby_enabled(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.nearby_enabled = on;
        dfe_vfs::settings::save(&self.settings);
        if on {
            self.start_nearby(cx);
        } else {
            self.stop_nearby(cx);
            self.notice = Some("Nearby Send is off".to_string());
            cx.notify();
        }
    }

    pub(crate) fn set_nearby_auto_accept(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.nearby_auto_accept = on;
        dfe_vfs::settings::save(&self.settings);
        cx.notify();
    }

    pub(crate) fn set_nearby_visibility(&mut self, visibility: Visibility, cx: &mut Context<Self>) {
        if let Some(service) = self.nearby.service.clone() {
            service.set_visibility(visibility);
            self.nearby.visibility = Some(visibility);
        }
        cx.notify();
    }

    pub(crate) fn refresh_nearby(&mut self, cx: &mut Context<Self>) {
        if let Some(service) = self.nearby.service.clone() {
            service.refresh();
            self.nearby.peers = service.peers();
            self.nearby.trusted = service.trusted();
        }
        cx.notify();
    }

    pub(crate) fn pair_nearby_peer(&mut self, peer: String, cx: &mut Context<Self>) {
        let Some(service) = self.nearby.service.clone() else {
            return;
        };
        if let Err(error) = service.pair(peer) {
            self.notice = Some(format!("Could not pair: {error}"));
        }
        cx.notify();
    }

    pub(crate) fn confirm_nearby_pairing(&mut self, ok: bool, cx: &mut Context<Self>) {
        let Some(prompt) = self.nearby.pairing.take() else {
            return;
        };
        if let Some(service) = self.nearby.service.clone() {
            service.confirm_pairing(prompt.peer, ok);
        }
        cx.notify();
    }

    pub(crate) fn measure_nearby_peer(&mut self, peer: String, cx: &mut Context<Self>) {
        let Some(service) = self.nearby.service.clone() else {
            return;
        };
        if self.nearby.measuring.contains(&peer) {
            return;
        }
        match service.measure_speed(peer.clone()) {
            Ok(_) => {
                self.nearby.speeds.remove(&peer);
                self.nearby.measuring.push(peer);
            }
            Err(error) => self.notice = Some(format!("Could not test speed: {error}")),
        }
        cx.notify();
    }

    pub(crate) fn forget_nearby_peer(&mut self, peer: String, cx: &mut Context<Self>) {
        if let Some(service) = self.nearby.service.clone() {
            if let Err(error) = service.forget(peer) {
                self.notice = Some(format!("Could not forget the device: {error}"));
            }
            self.nearby.peers = service.peers();
            self.nearby.trusted = service.trusted();
        }
        cx.notify();
    }

    pub(crate) fn cancel_nearby_transfer(&mut self, transfer: u64, cx: &mut Context<Self>) {
        if let Some(service) = self.nearby.service.clone() {
            service.cancel(transfer);
        }
        cx.notify();
    }

    pub(crate) fn open_nearby_send(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            self.notice = Some("Select files or folders to send".to_string());
            cx.notify();
            return;
        }
        if self.nearby.service.is_none() {
            self.notice = Some("Turn on Nearby Send in Settings first".to_string());
            cx.notify();
            return;
        }
        if let Some(service) = self.nearby.service.clone() {
            service.refresh();
            self.nearby.peers = service.peers();
        }
        self.nearby.send_paths = Some(paths);
        cx.notify();
    }

    pub(crate) fn send_nearby_to(&mut self, peer: Peer, cx: &mut Context<Self>) {
        let Some(paths) = self.nearby.send_paths.take() else {
            return;
        };
        let Some(service) = self.nearby.service.clone() else {
            return;
        };
        match service.send(peer.id.clone(), paths) {
            Ok(transfer) => {
                self.nearby.transfers.insert(
                    transfer,
                    TransferUi {
                        label: format!("Sending to {}", peer.name),
                        done: 0,
                        total: 0,
                        active: true,
                        incoming: false,
                        from: peer.name.clone(),
                    },
                );
                self.notice = Some(format!("Sending to {}…", peer.name));
            }
            Err(error) => self.notice = Some(format!("Could not send: {error}")),
        }
        cx.notify();
    }

    pub(crate) fn nearby_answer_offer(&mut self, accept: bool, cx: &mut Context<Self>) {
        let Some((offer, _)) = self.nearby.pending_offers.first().cloned() else {
            return;
        };
        self.nearby.pending_offers.remove(0);
        let Some(service) = self.nearby.service.clone() else {
            return;
        };
        if accept {
            let inbox = self.nearby_inbox();
            let _ = std::fs::create_dir_all(&inbox);
            service.accept(offer.id, inbox.to_string_lossy().to_string());
            self.nearby.transfers.insert(
                offer.transfer,
                TransferUi {
                    label: format!("Receiving from {}", offer.from_name),
                    done: 0,
                    total: offer.total_bytes,
                    active: true,
                    incoming: true,
                    from: offer.from_name.clone(),
                },
            );
            self.notice = Some(format!("Receiving from {}…", offer.from_name));
        } else {
            service.reject(offer.id);
        }
        cx.notify();
    }

    /// The settings page is open: let everyone on the network see this PC.
    pub(crate) fn nearby_page_opened(&mut self, cx: &mut Context<Self>) {
        if let Some(service) = self.nearby.service.clone() {
            service.set_visibility(Visibility::Everyone);
            self.nearby.visibility = Some(Visibility::Everyone);
            service.refresh();
            self.nearby.peers = service.peers();
        }
        cx.notify();
    }

    /// Left the settings page: go back to paired devices only.
    pub(crate) fn nearby_page_closed(&mut self, cx: &mut Context<Self>) {
        if let Some(service) = self.nearby.service.clone() {
            service.set_visibility(Visibility::Trusted);
            self.nearby.visibility = Some(Visibility::Trusted);
        }
        self.nearby.send_paths = None;
        cx.notify();
    }

    pub(crate) fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.set_page(AppPage::Settings, cx);
    }

    /// Drain the crate's events and expire unanswered offers. Returns false
    /// once the service stopped.
    pub(crate) fn nearby_poll(&mut self, cx: &mut Context<Self>) -> bool {
        let events = {
            let mut queue = self.nearby.events.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *queue)
        };
        let had_events = !events.is_empty();
        for event in events {
            self.handle_nearby_event(event, cx);
        }
        let now = Instant::now();
        let mut expired = 0usize;
        while self
            .nearby
            .pending_offers
            .first()
            .is_some_and(|(_, deadline)| *deadline <= now)
        {
            let (offer, _) = self.nearby.pending_offers.remove(0);
            if let Some(service) = self.nearby.service.clone() {
                service.reject(offer.id);
            }
            expired += 1;
        }
        if expired > 0 {
            self.notice = Some("An offer timed out".to_string());
        }
        if had_events || expired > 0 {
            cx.notify();
        }
        self.nearby.service.is_some()
    }

    fn handle_nearby_event(&mut self, event: NearbyEvent, _cx: &mut Context<Self>) {
        match event {
            NearbyEvent::Peers(peers) => {
                self.nearby.peers = peers;
                if let Some(service) = self.nearby.service.clone() {
                    self.nearby.trusted = service.trusted();
                }
            }
            NearbyEvent::Offer(offer) => {
                if !self
                    .nearby
                    .pending_offers
                    .iter()
                    .any(|(o, _)| o.id == offer.id)
                {
                    self.nearby
                        .pending_offers
                        .push((offer, Instant::now() + OFFER_LIFE));
                }
            }
            NearbyEvent::Receiving(offer) => {
                self.nearby.transfers.insert(
                    offer.transfer,
                    TransferUi {
                        label: format!("Receiving from {}", offer.from_name),
                        done: 0,
                        total: offer.total_bytes,
                        active: true,
                        incoming: true,
                        from: offer.from_name.clone(),
                    },
                );
                self.notice = Some(format!("Receiving from {}…", offer.from_name));
            }
            NearbyEvent::Progress(transfer, done, total) => {
                if let Some(entry) = self.nearby.transfers.get_mut(&transfer) {
                    entry.done = done;
                    if total > 0 {
                        entry.total = total;
                    }
                } else {
                    self.nearby.transfers.insert(
                        transfer,
                        TransferUi {
                            label: "Nearby transfer".to_string(),
                            done,
                            total,
                            active: true,
                            incoming: false,
                            from: String::new(),
                        },
                    );
                }
            }
            NearbyEvent::Finished(transfer, result) => {
                let entry = self.nearby.transfers.remove(&transfer);
                let incoming = entry.as_ref().is_some_and(|e| e.incoming);
                let from = entry.map(|e| e.from).unwrap_or_default();
                if result.ok {
                    if incoming {
                        mark_downloaded(&result.paths);
                        self.notice = Some(if result.paths.is_empty() {
                            format!("Received files from {from}")
                        } else {
                            format!("Received {} item(s) from {from}", result.paths.len())
                        });
                        for pane in &mut self.panes {
                            for tab in &mut pane.tabs {
                                let _ = tab.load();
                            }
                        }
                        self.refresh_visible();
                    } else {
                        self.notice = Some(format!("Sent to {from}"));
                    }
                } else if result.cancelled {
                    self.notice = Some("Nearby transfer cancelled".to_string());
                } else {
                    self.notice = Some(nearby_failure(result.error.as_deref()));
                }
            }
            NearbyEvent::PairingCode(peer, code) => {
                let name = self
                    .nearby
                    .peers
                    .iter()
                    .find(|p| p.id == peer)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| peer.clone());
                self.nearby.pairing = Some(PairPrompt { peer, name, code });
            }
            NearbyEvent::Paired(peer, ok) => {
                self.nearby.pairing = None;
                if let Some(service) = self.nearby.service.clone() {
                    self.nearby.peers = service.peers();
                    self.nearby.trusted = service.trusted();
                }
                let name = self
                    .nearby
                    .peers
                    .iter()
                    .find(|p| p.id == peer)
                    .map(|p| p.name.clone())
                    .unwrap_or(peer);
                self.notice = Some(if ok {
                    format!("Paired with {name}")
                } else {
                    "Pairing was not confirmed".to_string()
                });
            }
            NearbyEvent::Visibility(visibility) => {
                self.nearby.visibility = Some(visibility);
                if visibility == Visibility::Trusted {
                    self.notice = Some("Nearby Send now shows to paired devices only".to_string());
                }
            }
            NearbyEvent::Speed(peer, result) => {
                self.nearby.measuring.retain(|id| id != &peer);
                let name = self
                    .nearby
                    .peers
                    .iter()
                    .find(|p| p.id == peer)
                    .map(|p| p.name.clone())
                    .unwrap_or(peer.clone());
                if result.ok {
                    self.notice = Some(format!(
                        "Speed with {name}: {} up, {} down",
                        per_second(result.up_bps),
                        per_second(result.down_bps)
                    ));
                } else {
                    self.notice = Some(format!(
                        "Speed test with {name}: {}",
                        nearby_failure(result.error.as_deref())
                    ));
                }
                self.nearby.speeds.insert(peer, result);
            }
            NearbyEvent::Status(status) => {
                self.nearby.problem = match status {
                    NetStatus::Ready => None,
                    NetStatus::DiscoveryUnavailable { reason } => Some(reason),
                };
            }
        }
    }

    /// Settings > Nearby Send.
    /// Switch the palette and remember it.
    pub(crate) fn set_theme(&mut self, mode: &str, accent: &str, cx: &mut Context<Self>) {
        self.settings.theme_mode = mode.to_string();
        self.settings.accent = accent.to_string();
        dfe_vfs::settings::save(&self.settings);
        theme::apply(mode, accent);
        cx.notify();
    }

    /// Languages matching the picker's search text, in catalog order.
    pub(crate) fn language_matches(&self) -> Vec<&'static crate::i18n::Language> {
        let query = self
            .language_picker
            .as_ref()
            .map(|picker| picker.query.to_lowercase())
            .unwrap_or_default();
        crate::i18n::LANGUAGES
            .iter()
            .filter(|language| {
                query.is_empty()
                    || language.label.to_lowercase().contains(&query)
                    || language.native.to_lowercase().contains(&query)
                    || language.id.to_lowercase().contains(&query)
            })
            .collect()
    }

    pub(crate) fn choose_language(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.settings.language = id.to_string();
        dfe_vfs::settings::save(&self.settings);
        crate::i18n::apply(id);
        self.language_picker = None;
        cx.notify();
    }

    /// Enter in the picker takes the highlighted row.
    pub(crate) fn pick_active_language(&mut self, cx: &mut Context<Self>) {
        let active = self
            .language_picker
            .as_ref()
            .map(|picker| picker.active)
            .unwrap_or(0);
        let id = self
            .language_matches()
            .get(active)
            .map(|language| language.id);
        if let Some(id) = id {
            self.choose_language(id, cx);
        }
    }

    pub(crate) fn move_language_pick(&mut self, step: i32) {
        let count = self.language_matches().len();
        if count == 0 {
            return;
        }
        if let Some(picker) = self.language_picker.as_mut() {
            let next = picker.active as i32 + step;
            picker.active = next.rem_euclid(count as i32) as usize;
        }
    }

    /// The searchable language dropdown: a search field and the matching list.
    pub(crate) fn language_picker_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let matches = self.language_matches();
        let query = self
            .language_picker
            .as_ref()
            .map(|picker| picker.query.clone())
            .unwrap_or_default();
        let active = self
            .language_picker
            .as_ref()
            .map(|picker| picker.active)
            .unwrap_or(0);
        let current = crate::i18n::id();
        let rows: Vec<(&'static str, &'static str, &'static str, bool)> = matches
            .iter()
            .map(|language| {
                (
                    language.id,
                    language.native,
                    language.label,
                    language.id == current,
                )
            })
            .collect();
        let weak = cx.weak_entity();
        let list = uniform_list("language-rows", rows.len(), move |range, _window, _cx| {
            range
                .map(|index| {
                    let (id, native, label, selected) = rows[index];
                    let weak = weak.clone();
                    div()
                        .id(format!("language-row-{id}"))
                        .h(px(34.))
                        .px_2()
                        .flex_none()
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .when(selected, |row| row.bg(rgba(theme::accent_wash())))
                        .when(index == active, |row| row.bg(rgba(theme::hover())))
                        .hover(|style| style.bg(rgba(theme::hover_strong())))
                        .on_click(move |_: &ClickEvent, _window, cx| {
                            weak.update(cx, |this, cx| this.choose_language(id, cx))
                                .ok();
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(theme::FONT_UI))
                                .text_color(rgb(theme::text_soft()))
                                .child(native),
                        )
                        .child(
                            div()
                                .text_size(px(theme::FONT_META))
                                .text_color(rgb(theme::faint()))
                                .child(label),
                        )
                        .when(selected, |row| {
                            row.child(icons::icon(icons::CHECK, 12., theme::accent()))
                        })
                })
                .collect::<Vec<_>>()
        })
        .h(px(300.))
        .w_full();
        div()
            .id("language-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::scrim()))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.language_picker = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("language-panel")
                    .w(px(430.))
                    .rounded(px(theme::RADIUS_XL))
                    .border_1()
                    .border_color(rgba(theme::border_strong()))
                    .bg(rgb(theme::popover()))
                    .shadow_lg()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .child(
                        div()
                            .text_size(px(theme::FONT_HEADLINE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::text()))
                            .child(crate::i18n::t("settings-language")),
                    )
                    .child(
                        div()
                            .h(px(34.))
                            .px_2()
                            .rounded(px(theme::RADIUS_SM))
                            .border_1()
                            .border_color(rgba(theme::accent_alpha(0x55)))
                            .bg(rgb(theme::raised()))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icons::icon(icons::SEARCH, 13., theme::muted()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::FONT_UI))
                                    .text_color(rgb(if query.is_empty() {
                                        theme::faint()
                                    } else {
                                        theme::text()
                                    }))
                                    .child(if query.is_empty() {
                                        "Search languages…".to_string()
                                    } else {
                                        query
                                    }),
                            )
                            .child(div().w(px(1.)).h(px(14.)).bg(rgb(theme::accent()))),
                    )
                    .child(list),
            )
    }

    pub(crate) fn settings_view(&mut self, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let enabled = self.settings.nearby_enabled;
        let auto = self.settings.nearby_auto_accept;
        let visibility = self.nearby.visibility.unwrap_or(Visibility::Trusted);
        let problem = self.nearby.problem.clone();
        let peers = self.nearby.peers.clone();
        let trusted = self.nearby.trusted.clone();
        let measuring = self.nearby.measuring.clone();
        let speeds = self.nearby.speeds.clone();
        let port = self.nearby.service.as_ref().map(|s| s.port()).unwrap_or(0);
        let name = self.nearby_name();

        let mut page = div()
            .id("settings-page")
            .size_full()
            .overflow_y_scroll()
            .scrollbar_width(px(8.))
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .font_family(theme::DISPLAY_FONT)
                            .text_size(px(theme::FONT_DISPLAY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::text()))
                            .child("Settings"),
                    )
                    .child(
                        div()
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::muted()))
                            .child("Nearby Send, previews, updates, the Explorer menu and the low disk warning"),
                    ),
            )
            .child(
                nearby_card(
                    icons::EXTERNAL_LINK,
                    crate::i18n::t("settings-nearby"),
                    "Off by default. When it is on, the app listens on a network port while it runs and finds other devices on the same local network. Files go directly from device to device over an encrypted connection, with no server and no account. Windows Firewall may ask once: allow private networks.",
                    ui::pill_button(
                        "nearby-toggle",
                        if enabled { "On" } else { "Off" },
                        icons::CHECK,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let on = !this.settings.nearby_enabled;
                        this.set_nearby_enabled(on, cx);
                    })),
                ),
            );

        let preview_bottom = self.settings.preview_bottom;
        page = page.child(nearby_card(
            icons::PANEL_RIGHT,
            crate::i18n::t("settings-preview"),
            "Dock the live preview beside the file list or under it. Audio, video, CSV, e-mail, hex, archive contents and Word documents all preview here.",
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    ui::pill_button("preview-side", "Right side", icons::PANEL_RIGHT)
                        .when(!preview_bottom, |b| b.bg(rgba(theme::accent_wash())))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.settings.preview_bottom = false;
                            dfe_vfs::settings::save(&this.settings);
                            cx.notify();
                        })),
                )
                .child(
                    ui::pill_button("preview-bottom-pos", "Bottom", icons::LIST)
                        .when(preview_bottom, |b| b.bg(rgba(theme::accent_wash())))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.settings.preview_bottom = true;
                            dfe_vfs::settings::save(&this.settings);
                            cx.notify();
                        })),
                )
                .into_any_element(),
        ));

        page = page.child(nearby_card(
            icons::DOWNLOAD,
            crate::i18n::t("settings-updates"),
            "Checks GitHub once a week for a newer release and offers to install it. Nothing is downloaded until you say so.",
            ui::pill_button("check-updates", "Check for updates", icons::ROTATE_CW)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.check_updates_now(cx))),
        ));

        page = page.child(nearby_card(
            icons::TERMINAL,
            "Terminal",
            "A real shell in a page, opened in the folder you are browsing. The right-click menu's Open terminal here lands on the same page.",
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    ui::pill_button("open-terminal-cmd", "Command Prompt", icons::TERMINAL)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.open_terminal_with(dfe_vfs::terminal::Shell::Cmd, cx);
                        })),
                )
                .child(
                    ui::pill_button("open-terminal-powershell", "PowerShell", icons::TERMINAL)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.open_terminal_with(dfe_vfs::terminal::Shell::PowerShell, cx);
                        })),
                )
                .into_any_element(),
        ));

        let dark = theme::is_dark();
        let accent_now = theme::accent_name();
        let mut accent_row = div().flex().flex_wrap().items_center().gap_1();
        for accent in theme::ACCENTS {
            let active = accent.name == accent_now;
            let swatch = if dark { accent.dark } else { accent.light };
            let name = accent.name;
            accent_row = accent_row.child(
                div()
                    .id(format!("accent-{name}"))
                    .h(px(28.))
                    .px_2()
                    .rounded(px(theme::RADIUS_SM))
                    .border_1()
                    .border_color(rgba(if active {
                        theme::accent()
                    } else {
                        theme::border()
                    }))
                    .when(active, |pill| pill.bg(rgba(theme::accent_wash())))
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .cursor_pointer()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(if active {
                        theme::accent_soft()
                    } else {
                        theme::text_soft()
                    }))
                    .hover(|style| style.bg(rgba(theme::hover())))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_theme(if dark { "dark" } else { "light" }, name, cx);
                    }))
                    .child(div().size(px(10.)).rounded_full().bg(rgb(swatch)))
                    .child(name)
                    .when(active, |pill| {
                        pill.child(icons::icon(icons::CHECK, 11., theme::accent()))
                    }),
            );
        }
        page = page.child(nearby_card(
            icons::EYE,
            crate::i18n::t("settings-appearance"),
            "The light Kestrel workspace or its dark twin, plus the accent colour used for buttons, selection and highlights. Changes apply at once.",
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            ui::pill_button("theme-light", "Light", icons::EYE)
                                .when(!dark, |pill| pill.bg(rgba(theme::accent_wash())))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.set_theme("light", accent_now, cx);
                                })),
                        )
                        .child(
                            ui::pill_button("theme-dark", "Dark", icons::EYE)
                                .when(dark, |pill| pill.bg(rgba(theme::accent_wash())))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.set_theme("dark", accent_now, cx);
                                })),
                        ),
                )
                .child(accent_row),
        ));

        page = page.child(nearby_card(
            icons::TYPE,
            crate::i18n::t("settings-language"),
            "Interface language. Text without a translation stays in English.",
            ui::pill_button(
                "language-picker",
                crate::i18n::native(),
                icons::CHEVRON_DOWN,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.language_picker = Some(crate::app::LanguagePicker::default());
                cx.notify();
            })),
        ));

        let units = if self.settings.size_units.is_empty() {
            "binary"
        } else {
            self.settings.size_units.as_str()
        };
        page = page.child(nearby_card(
            icons::HARD_DRIVE,
            "Size units",
            "How file sizes are written: 1024-based KB/MB/GB (the Windows default), IEC KiB/MiB/GiB, or 1000-based kB/MB/GB.",
            div()
                .flex()
                .items_center()
                .gap_2()
                .children(
                    [
                        ("binary", "KB/MB/GB"),
                        ("iec", "KiB/MiB/GiB"),
                        ("decimal", "1000-based"),
                    ]
                    .into_iter()
                    .map(|(id, label)| {
                        ui::pill_button(format!("size-units-{id}"), label, icons::CHECK)
                            .when(units == id, |pill| pill.bg(rgba(theme::accent_wash())))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.settings.size_units = id.to_string();
                                dfe_vfs::settings::save(&this.settings);
                                crate::state::set_size_units(id);
                                cx.notify();
                            }))
                    }),
                ),
        ));

        let explorer_menu = dfe_vfs::shell::explorer_menu_registered();
        page = page.child(nearby_card(
            icons::EXTERNAL_LINK,
            crate::i18n::t("settings-explorer-menu"),
            "Add \"Open in RustEx\" to the right-click menu of folders, drives and folder backgrounds. Windows does not let another app replace Explorer as the system file manager.",
            ui::pill_button(
                "explorer-menu-toggle",
                if explorer_menu { "On" } else { "Off" },
                icons::CHECK,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let enable = !dfe_vfs::shell::explorer_menu_registered();
                match dfe_vfs::shell::set_explorer_menu(enable) {
                    Ok(()) => {
                        this.notice = Some(if enable {
                            "Explorer menu entries added".to_string()
                        } else {
                            "Explorer menu entries removed".to_string()
                        });
                    }
                    Err(error) => this.notice = Some(error),
                }
                cx.notify();
            })),
        ));

        let starts_with_windows = dfe_vfs::shell::starts_with_windows();
        page = page.child(nearby_card(
            icons::MONITOR,
            crate::i18n::t("settings-startup"),
            "Starts RustEx when you sign in, through the per-user Run key (no administrator rights needed).",
            ui::pill_button(
                "start-with-windows",
                if starts_with_windows { "On" } else { "Off" },
                icons::CHECK,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let enable = !dfe_vfs::shell::starts_with_windows();
                match dfe_vfs::shell::set_start_with_windows(enable) {
                    Ok(()) => {
                        this.notice = Some(if enable {
                            "RustEx will start with Windows".to_string()
                        } else {
                            "RustEx will no longer start with Windows".to_string()
                        });
                    }
                    Err(error) => this.notice = Some(error),
                }
                cx.notify();
            })),
        ));

        #[derive(Clone, Copy)]
        enum ToolLaunch {
            Spawn,
            Shell,
            Elevated,
        }

        let mut tools_row = div().flex().flex_wrap().gap_1();
        // RustEx has no virtual "This PC" folder: the Explorer page reopens
        // the tab's last folder, so devices live on the Dashboard instead.
        tools_row = tools_row.child(
            ui::pill_button("win-tool-this-pc", "This PC", icons::HARD_DRIVE)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_dashboard(cx))),
        );
        for (label, program, launch) in [
            ("Task Manager", "taskmgr.exe", ToolLaunch::Spawn),
            ("Services", "services.msc", ToolLaunch::Shell),
            ("Event Viewer", "eventvwr.exe", ToolLaunch::Spawn),
            ("Disk Cleanup", "cleanmgr.exe", ToolLaunch::Spawn),
            // Both manifests require administrator rights, so a plain spawn
            // fails with error 740; they must go through the UAC prompt.
            ("Registry Editor", "regedit.exe", ToolLaunch::Elevated),
            (
                "System Restore",
                r"System32\rstrui.exe",
                ToolLaunch::Elevated,
            ),
            (
                "Windows Update",
                "ms-settings:windowsupdate",
                ToolLaunch::Shell,
            ),
        ] {
            tools_row = tools_row.child(
                ui::pill_button(format!("win-tool-{label}"), label, icons::APP_WINDOW).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| match launch {
                        ToolLaunch::Shell => crate::app::open_path(program),
                        ToolLaunch::Spawn => {
                            let _ = std::process::Command::new(program).spawn();
                        }
                        ToolLaunch::Elevated => {
                            let root = std::env::var_os("WINDIR")
                                .map(std::path::PathBuf::from)
                                .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
                            let path = root.join(program);
                            if !dfe_vfs::run_elevated_detached(&path.to_string_lossy(), &[]) {
                                this.notice = Some(format!("{label} could not be opened"));
                                cx.notify();
                            }
                        }
                    }),
                ),
            );
        }
        page = page.child(nearby_card_stacked(
            icons::APP_WINDOW,
            crate::i18n::t("settings-windows-tools"),
            "The built-in maintenance tools, opened in place.",
            tools_row,
        ));

        page = page.child(self.low_disk_card(cx));

        if !enabled {
            return page;
        }

        if let Some(problem) = problem {
            page = page.child(nearby_card(
                icons::SHIELD_ALERT,
                "Nearby discovery is not available",
                &problem,
                div().into_any_element(),
            ));
        }

        page = page
            .child(nearby_card(
                icons::MONITOR,
                &format!("This computer: {name}"),
                &format!(
                    "Listening on UDP port {} · paired-device files arrive in {} · you can see other devices, and they can see you, while this page is open",
                    port,
                    self.nearby_inbox().display()
                ),
                ui::pill_button("nearby-refresh", "Refresh", icons::ROTATE_CW).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| this.refresh_nearby(cx)),
                ),
            ))
            .child(nearby_card(
                icons::APP_WINDOW,
                "Who can see this computer",
                "Paired devices only is the safe default. Everyone lasts ten minutes, then goes back to paired devices. To pair with a new device or receive from one, at least one side must be visible to everyone.",
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        ui::pill_button(
                            "nearby-vis-trusted",
                            "Paired devices only",
                            icons::CHECK,
                        )
                        .when(visibility == Visibility::Trusted, |b| {
                            b.bg(rgba(theme::accent_wash()))
                        })
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.set_nearby_visibility(Visibility::Trusted, cx);
                        })),
                    )
                    .child(
                        ui::pill_button(
                            "nearby-vis-everyone",
                            "Everyone for 10 minutes",
                            icons::EXTERNAL_LINK,
                        )
                        .when(visibility == Visibility::Everyone, |b| {
                            b.bg(rgba(theme::accent_wash()))
                        })
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.set_nearby_visibility(Visibility::Everyone, cx);
                        })),
                    )
                    .into_any_element(),
            ))
            .child(nearby_card(
                icons::DOWNLOAD,
                "Accept from paired devices without asking",
                "Paired devices send straight into the inbox folder. Other devices always ask you first.",
                ui::pill_button(
                    "nearby-auto",
                    if auto { "On" } else { "Off" },
                    icons::CHECK,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    let on = !this.settings.nearby_auto_accept;
                    this.set_nearby_auto_accept(on, cx);
                })),
            ));

        page = page.child(ui::section_label("PAIRED DEVICES"));
        if trusted.is_empty() {
            page = page.child(
                div()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::faint()))
                    .child("No paired devices yet. Pair with a nearby device using the same six-digit code on both screens."),
            );
        } else {
            for (index, peer) in trusted.into_iter().enumerate() {
                let online = peers.iter().any(|p| p.id == peer.id);
                let speed = speed_text(&peer, measuring.contains(&peer.id), speeds.get(&peer.id));
                let mut desc = "Paired".to_string();
                if let Some(speed) = speed {
                    desc = format!("{desc} · {speed}");
                }
                let speed_id = peer.id.clone();
                let forget_id = peer.id.clone();
                page = page.child(
                    div()
                        .rounded(px(theme::RADIUS_LG))
                        .bg(rgb(theme::panel()))
                        .p_3()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(icons::icon(icons::CHECK, 16., theme::emerald()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::FONT_UI))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(theme::text()))
                                        .child(peer.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(theme::FONT_TINY))
                                        .text_color(rgb(theme::faint()))
                                        .child(desc),
                                ),
                        )
                        .when(online, |row| {
                            row.child(
                                ui::pill_button(
                                    ("nearby-trusted-speed", index),
                                    "Test speed",
                                    icons::ROTATE_CW,
                                )
                                .on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| {
                                        this.measure_nearby_peer(speed_id.clone(), cx);
                                    },
                                )),
                            )
                        })
                        .child(
                            ui::pill_button(("nearby-forget", index), "Forget", icons::X).on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.forget_nearby_peer(forget_id.clone(), cx);
                                }),
                            ),
                        ),
                );
            }
        }

        page = page.child(ui::section_label("NEARBY DEVICES"));
        if peers.is_empty() {
            page = page.child(
                div()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::faint()))
                    .child("No nearby devices found. The other computer must have the app open with Nearby Send on. If the two are not paired yet, make sure at least one side is visible to everyone."),
            );
        } else {
            for (index, peer) in peers.into_iter().enumerate() {
                let os = match peer.os.as_str() {
                    "windows" => "Windows",
                    "macos" => "macOS",
                    "linux" => "Linux",
                    other => other,
                };
                let speed = speed_text(&peer, measuring.contains(&peer.id), speeds.get(&peer.id));
                let mut desc = if peer.trusted {
                    format!("{os} · Paired")
                } else {
                    format!("{os} · Not paired")
                };
                if let Some(speed) = speed {
                    desc = format!("{desc} · {speed}");
                }
                let speed_id = peer.id.clone();
                let pair_id = peer.id.clone();
                let trusted = peer.trusted;
                page = page.child(
                    div()
                        .rounded(px(theme::RADIUS_LG))
                        .bg(rgb(theme::panel()))
                        .p_3()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(icons::icon(
                            if trusted {
                                icons::CHECK
                            } else {
                                icons::MONITOR
                            },
                            16.,
                            if trusted {
                                theme::emerald()
                            } else {
                                theme::slate()
                            },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::FONT_UI))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(theme::text()))
                                        .child(peer.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(theme::FONT_TINY))
                                        .text_color(rgb(theme::faint()))
                                        .child(desc),
                                ),
                        )
                        .child(
                            ui::pill_button(
                                ("nearby-speed", index),
                                if measuring.contains(&peer.id) {
                                    "Testing…"
                                } else {
                                    "Test speed"
                                },
                                icons::ROTATE_CW,
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.measure_nearby_peer(speed_id.clone(), cx);
                                },
                            )),
                        )
                        .when(!trusted, |row| {
                            row.child(
                                ui::pill_button(("nearby-pair", index), "Pair", icons::PLUS)
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.pair_nearby_peer(pair_id.clone(), cx);
                                    })),
                            )
                        }),
                );
            }
        }
        page
    }
}

/// The crate's English refusal reasons, in words the user meets.
fn nearby_failure(error: Option<&str>) -> String {
    let text = error.unwrap_or_default();
    if text.contains("only takes files from its trusted devices") {
        "The device takes files from paired devices only. Pair with it first.".to_string()
    } else if text.contains("declined") {
        "The other device declined.".to_string()
    } else if text.contains("did not answer")
        || text.contains("no answer")
        || text.contains("timed out")
    {
        "The device did not answer.".to_string()
    } else if text.contains("busy with another speed test") {
        "The device is busy with a speed test. Try again in a few seconds.".to_string()
    } else if text.contains("busy with other offers") {
        "That device already has an offer waiting for you.".to_string()
    } else if text.contains("arrived damaged") {
        "A file arrived damaged. Send again to resume the missing part.".to_string()
    } else if text.is_empty() {
        "The transfer stopped early.".to_string()
    } else {
        text.to_string()
    }
}

fn per_second(bps: u64) -> String {
    format!("{}/s", format_bytes(bps))
}

/// The speed part of a device's line: measured, estimated or the round trip.
fn speed_text(peer: &Peer, measuring: bool, last: Option<&SpeedResult>) -> Option<String> {
    if measuring {
        return Some("testing speed…".to_string());
    }
    match last {
        Some(result) if result.ok => {
            return Some(format!(
                "{} up · {} down · {} ms",
                per_second(result.up_bps),
                per_second(result.down_bps),
                result.rtt_ms
            ));
        }
        Some(result) => {
            return Some(format!(
                "Not measured: {}",
                nearby_failure(result.error.as_deref())
            ));
        }
        None => {}
    }
    if peer.estimate_bps == 0 {
        return (peer.rtt_ms > 0).then(|| format!("{} ms", peer.rtt_ms));
    }
    match peer.estimate_source {
        EstimateSource::Measured => Some(format!("~{}", per_second(peer.estimate_bps))),
        EstimateSource::Transfer => Some(format!("~{}", per_second(peer.estimate_bps))),
        EstimateSource::Link => Some(format!("≈ {} (link)", per_second(peer.estimate_bps))),
        EstimateSource::Unknown => None,
    }
}

/// Mark received files as downloaded so SmartScreen asks before they run.
fn mark_downloaded(paths: &[String]) {
    #[cfg(windows)]
    {
        let paths = paths.to_vec();
        std::thread::spawn(move || {
            for path in paths {
                mark_tree(std::path::Path::new(&path));
            }
        });
    }
    #[cfg(not(windows))]
    let _ = paths;
}

#[cfg(windows)]
fn mark_tree(path: &std::path::Path) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_dir() {
        if let Ok(entries) = std::fs::read_dir(path) {
            for entry in entries.flatten() {
                mark_tree(&entry.path());
            }
        }
    } else if meta.is_file() {
        let mut stream = path.as_os_str().to_os_string();
        stream.push(":Zone.Identifier");
        let _ = std::fs::write(
            std::path::PathBuf::from(stream),
            b"[ZoneTransfer]\r\nZoneId=3\r\n",
        );
    }
}

impl ExplorerApp {
    pub(crate) fn nearby_offer_modal(&mut self, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let Some((offer, _)) = self.nearby.pending_offers.first().cloned() else {
            return div().id("nearby-offer-empty");
        };
        let waiting = self.nearby.pending_offers.len().saturating_sub(1);
        let names = if offer.names.len() <= 3 {
            offer.names.join(", ")
        } else {
            format!(
                "{} and {} more",
                offer.names[..3].join(", "),
                offer.names.len() - 3
            )
        };
        div()
            .id("nearby-offer-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::scrim()))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.nearby_answer_offer(false, cx);
            }))
            .child(
                div()
                    .id("nearby-offer-panel")
                    .w(px((self.window_width - 48.).min(480.)))
                    .rounded(px(theme::RADIUS_XL))
                    .border_1()
                    .border_color(rgba(theme::border_strong()))
                    .bg(rgb(theme::popover()))
                    .shadow_lg()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icons::icon(icons::DOWNLOAD, 18., theme::accent()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(theme::DISPLAY_FONT)
                                    .text_size(px(theme::FONT_HEADLINE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::text()))
                                    .child(format!("{} wants to send files", offer.from_name)),
                            )
                            .when(waiting > 0, |row| {
                                row.child(ui::badge(format!("+{waiting}")))
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::text_soft()))
                            .child(format!(
                                "{} · {} file(s) · {}",
                                names,
                                offer.file_count,
                                format_bytes(offer.total_bytes)
                            )),
                    )
                    .when(!offer.trusted, |panel| {
                        panel.child(
                            div()
                                .rounded(px(theme::RADIUS_SM))
                                .bg(rgba(theme::accent_wash()))
                                .p_2()
                                .text_size(px(theme::FONT_TINY))
                                .text_color(rgb(theme::muted()))
                                .child("Unpaired device: its name is not verified. Accept only if you expect this."),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                ui::pill_button("nearby-offer-decline", "Decline", icons::X)
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.nearby_answer_offer(false, cx);
                                    })),
                            )
                            .child(
                                ui::pill_button("nearby-offer-accept", "Accept", icons::CHECK)
                                    .bg(rgb(theme::accent()))
                                    .text_color(rgb(theme::on_accent()))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.nearby_answer_offer(true, cx);
                                    })),
                            ),
                    ),
            )
    }

    pub(crate) fn nearby_pair_modal(&mut self, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let Some(prompt) = self.nearby.pairing.clone() else {
            return div().id("nearby-pair-empty");
        };
        let code = if prompt.code.len() == 6 {
            format!("{} {}", &prompt.code[..3], &prompt.code[3..])
        } else {
            prompt.code.clone()
        };
        div()
            .id("nearby-pair-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::scrim()))
            .child(
                div()
                    .id("nearby-pair-panel")
                    .w(px((self.window_width - 48.).min(440.)))
                    .rounded(px(theme::RADIUS_XL))
                    .border_1()
                    .border_color(rgba(theme::border_strong()))
                    .bg(rgb(theme::popover()))
                    .shadow_lg()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icons::icon(icons::CHECK, 18., theme::accent()))
                            .child(
                                div()
                                    .font_family(theme::DISPLAY_FONT)
                                    .text_size(px(theme::FONT_HEADLINE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::text()))
                                    .child(format!("Pair with {}", prompt.name)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::text_soft()))
                            .child("Check that the other computer shows the same six-digit code. Paired devices can send to each other without asking again."),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_center()
                            .py_2()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(34.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::text()))
                            .child(code),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                ui::pill_button("nearby-pair-cancel", "Cancel", icons::X)
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.confirm_nearby_pairing(false, cx);
                                    })),
                            )
                            .child(
                                ui::pill_button("nearby-pair-confirm", "Pair", icons::CHECK)
                                    .bg(rgb(theme::accent()))
                                    .text_color(rgb(theme::on_accent()))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.confirm_nearby_pairing(true, cx);
                                    })),
                            ),
                    ),
            )
    }

    pub(crate) fn nearby_send_modal(&mut self, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let Some(paths) = self.nearby.send_paths.clone() else {
            return div().id("nearby-send-empty");
        };
        let peers = self.nearby.peers.clone();
        let mut list = div()
            .id("nearby-send-list")
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(280.))
            .overflow_y_scroll();
        if peers.is_empty() {
            list = list.child(
                div()
                    .py_4()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::faint()))
                    .child("No nearby devices found. Make sure the other computer has Nearby Send on and is discoverable."),
            );
        }
        for (index, peer) in peers.into_iter().enumerate() {
            let target = peer.clone();
            let desc = if peer.trusted {
                "Paired".to_string()
            } else {
                format!("Not paired · {}", peer.os)
            };
            list = list.child(
                div()
                    .id(("nearby-send-peer", index))
                    .h(px(50.))
                    .px_3()
                    .rounded(px(theme::RADIUS_MD))
                    .border_1()
                    .border_color(rgba(theme::border_soft()))
                    .bg(rgb(theme::raised()))
                    .flex()
                    .items_center()
                    .gap_3()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::raised_hover())))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.send_nearby_to(target.clone(), cx);
                    }))
                    .child(icons::icon(
                        if peer.trusted {
                            icons::CHECK
                        } else {
                            icons::MONITOR
                        },
                        16.,
                        if peer.trusted {
                            theme::emerald()
                        } else {
                            theme::slate()
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(theme::FONT_UI))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::text()))
                                    .child(peer.name),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::FONT_TINY))
                                    .text_color(rgb(theme::faint()))
                                    .child(desc),
                            ),
                    ),
            );
        }
        div()
            .id("nearby-send-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::scrim()))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.nearby.send_paths = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("nearby-send-panel")
                    .w(px((self.window_width - 48.).min(460.)))
                    .rounded(px(theme::RADIUS_XL))
                    .border_1()
                    .border_color(rgba(theme::border_strong()))
                    .bg(rgb(theme::popover()))
                    .shadow_lg()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .child(
                        div()
                            .font_family(theme::DISPLAY_FONT)
                            .text_size(px(theme::FONT_HEADLINE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::text()))
                            .child(format!("Send {} item(s) to…", paths.len())),
                    )
                    .child(list)
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .child(
                                ui::pill_button(
                                    "nearby-send-settings",
                                    "Nearby settings",
                                    icons::APP_WINDOW,
                                )
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        this.nearby.send_paths = None;
                                        this.open_settings(cx);
                                    },
                                )),
                            )
                            .child(
                                ui::pill_button("nearby-send-cancel", "Cancel", icons::X).on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.nearby.send_paths = None;
                                        cx.notify();
                                    }),
                                ),
                            ),
                    ),
            )
    }

    pub(crate) fn nearby_transfer_pill(&mut self, cx: &mut Context<Self>) -> Div {
        let Some((id, label, done, total)) = self
            .nearby
            .transfers
            .iter()
            .filter(|(_, t)| t.active)
            .min_by_key(|(id, _)| **id)
            .map(|(id, t)| (*id, t.label.clone(), t.done, t.total))
        else {
            return div();
        };
        let ratio = if total == 0 {
            0.
        } else {
            (done as f32 / total as f32).clamp(0., 1.)
        };
        let percent = (ratio * 100.).round() as u32;
        div()
            .rounded_full()
            .bg(rgb(theme::popover()))
            .shadow_sm()
            .pl_3()
            .pr_2()
            .py_1p5()
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .size(px(28.))
                    .rounded_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgba(theme::accent_wash()))
                    .child(icons::icon(icons::EXTERNAL_LINK, 14., theme::accent())),
            )
            .child(
                div()
                    .w(px(190.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::FONT_TINY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::text_soft()))
                                    .child(label),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .font_family(theme::MONO_FONT)
                                    .font_features(ui::tnum())
                                    .text_size(px(theme::FONT_TINY))
                                    .text_color(rgb(theme::accent()))
                                    .child(format!("{percent}%")),
                            ),
                    )
                    .child(
                        div()
                            .h(px(6.))
                            .w_full()
                            .rounded_full()
                            .overflow_hidden()
                            .bg(rgba(theme::track()))
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(rgb(theme::accent()))
                                    .w(gpui::relative(ratio)),
                            ),
                    ),
            )
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .font_features(ui::tnum())
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::faint()))
                    .child(format!("{} / {}", format_bytes(done), format_bytes(total))),
            )
            .child(
                div()
                    .id("nearby-transfer-cancel")
                    .size(px(20.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgba(theme::hover_strong())))
                    .active(|style| style.opacity(0.7))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.cancel_nearby_transfer(id, cx);
                    }))
                    .child(icons::icon(icons::X, 11., theme::muted())),
            )
    }
}

pub(crate) fn nearby_card(
    icon: &'static [u8],
    title: &str,
    description: &str,
    action: impl gpui::IntoElement,
) -> Div {
    div()
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(theme::panel()))
        .p_3()
        .flex()
        .items_start()
        .gap_3()
        .child(
            div()
                .size(px(32.))
                .flex_none()
                .rounded(px(theme::RADIUS_MD))
                .bg(rgba(theme::accent_wash()))
                .flex()
                .items_center()
                .justify_center()
                .child(icons::icon(icon, 16., theme::accent())),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(px(theme::FONT_TITLE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::text()))
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::muted()))
                        .child(description.to_string()),
                ),
        )
        .child(action)
}

/// Like [`nearby_card`], but the action gets its own full-width row - for
/// long action rows such as many buttons, which would squeeze the text.
pub(crate) fn nearby_card_stacked(
    icon: &'static [u8],
    title: &str,
    description: &str,
    action: impl gpui::IntoElement,
) -> Div {
    div()
        .rounded(px(theme::RADIUS_LG))
        .bg(rgb(theme::panel()))
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_start()
                .gap_3()
                .child(
                    div()
                        .size(px(32.))
                        .flex_none()
                        .rounded(px(theme::RADIUS_MD))
                        .bg(rgba(theme::accent_wash()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icons::icon(icon, 16., theme::accent())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(theme::FONT_TITLE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::text()))
                                .child(title.to_string()),
                        )
                        .child(
                            div()
                                .text_size(px(theme::FONT_META))
                                .text_color(rgb(theme::muted()))
                                .child(description.to_string()),
                        ),
                ),
        )
        .child(action)
}
