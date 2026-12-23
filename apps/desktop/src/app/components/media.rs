//! The Media Engine page: playback, waveform scrubber, subtitles, PiP,
//! playlist and the player's own settings. Playback uses libmpv (mpv + FFmpeg)
//! libmpv embedded in an owned window
//! drawn over the video area; everything else is GPUI.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, MouseButton, MouseDownEvent, ParentElement,
    RenderImage, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, anchored, div,
    img, point, prelude::*, px, rgb, rgba,
};

use crate::app::media_engine::{self, MediaEvent, PlaybackState, VideoRect};
use crate::app::{ExplorerApp, menu_divider};
use crate::icons;
use crate::theme;

const WAVE_BARS: usize = 120;
static SEEK_BOUNDS: Mutex<(f32, f32, f32, f32)> = Mutex::new((0., 0., 0., 0.));
/// Screen origin (physical px) and scale factor of the app window, used to map
/// right clicks on the native video window into GPUI window coordinates.
static WINDOW_METRICS: Mutex<(f32, f32, f32)> = Mutex::new((0., 0., 1.));

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum TrackMenuPage {
    Root,
    Audio,
    Subtitles,
}

#[derive(Clone)]
pub(crate) struct TrackMenuUi {
    pub x: f32,
    pub y: f32,
    pub page: TrackMenuPage,
    /// True when the root panel is shown (right click); false for a header button.
    pub root_visible: bool,
    pub audio: Vec<media_engine::MediaTrack>,
    pub subtitles: Vec<media_engine::MediaTrack>,
}

/// State of the media page while a file is loaded or playing.
pub(crate) struct MediaPlayerUi {
    pub path: String,
    pub name: String,
    pub is_video: bool,
    pub cover: Option<Arc<RenderImage>>,
    pub waveform: Option<Arc<Vec<f32>>>,
    pub settings_open: bool,
    pub fullscreen: bool,
    pub playlist: Vec<String>,
    pub playlist_index: usize,
    pub error: Option<String>,
    pub state: PlaybackState,
    pub track_menu: Option<TrackMenuUi>,
}

#[cfg(windows)]
pub(crate) fn window_hwnd(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
        _ => None,
    }
}

#[cfg(not(windows))]
pub(crate) fn window_hwnd(_window: &Window) -> Option<isize> {
    None
}

pub(crate) fn remember_window(window: &Window) {
    if let Some(hwnd) = window_hwnd(window) {
        media_engine::remember_parent(hwnd);
        let (x, y) = media_engine::client_screen_origin(hwnd);
        let scale = window.scale_factor();
        if let Ok(mut guard) = WINDOW_METRICS.lock() {
            *guard = (x as f32, y as f32, if scale > 0.0 { scale } else { 1.0 });
        }
    }
}

fn track_menu_empty(text: &str) -> Div {
    div()
        .px_2()
        .py_2()
        .text_size(px(theme::FONT_TINY))
        .text_color(rgb(theme::faint()))
        .child(text.to_string())
}

fn format_clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0);
    let total = seconds as u64;
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let secs = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}

fn media_playlist(path: &Path) -> Vec<String> {
    let Some(parent) = path.parent() else {
        return vec![path.to_string_lossy().to_string()];
    };
    let mut items: Vec<PathBuf> = std::fs::read_dir(parent)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|candidate| candidate.is_file() && dfe_vfs::is_media_file(candidate))
                .collect()
        })
        .unwrap_or_default();
    items.sort_by_key(|item| {
        item.file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    });
    let own = path.to_string_lossy().to_string();
    let mut names: Vec<String> = items
        .iter()
        .map(|item| item.to_string_lossy().to_string())
        .collect();
    if !names.iter().any(|item| item.eq_ignore_ascii_case(&own)) {
        names.push(own);
    }
    names
}

impl ExplorerApp {
    /// Sidebar "Media Engine": show the player page without interrupting playback.
    pub(crate) fn open_media_page(&mut self, cx: &mut Context<Self>) {
        if self.page != crate::app::AppPage::Media {
            self.set_page(crate::app::AppPage::Media, cx);
        }
        if self.media.is_some() {
            self.start_media_tick(cx);
        }
        cx.notify();
    }

    /// Open a media file in the built-in player (double-click or Play action).
    pub(crate) fn open_media_file(&mut self, path: String, cx: &mut Context<Self>) {
        let disk_path: PathBuf = if dfe_vfs::is_inside_archive(&path) {
            match dfe_vfs::archive::materialize(&path) {
                Ok(path) => path,
                Err(error) => {
                    self.notice = Some(format!("Could not read the file: {error}"));
                    cx.notify();
                    return;
                }
            }
        } else if dfe_vfs::is_remote_path(&path) {
            match dfe_vfs::materialize_remote(&path) {
                Ok(path) => path,
                Err(error) => {
                    self.notice = Some(format!("Could not fetch the file: {error}"));
                    cx.notify();
                    return;
                }
            }
        } else {
            PathBuf::from(&path)
        };
        if !dfe_vfs::is_media_file(&disk_path) {
            self.notice = Some("Not an audio or video file".to_string());
            cx.notify();
            return;
        }
        if self
            .media
            .as_ref()
            .is_some_and(|media| media.track_menu.is_some())
        {
            media_engine::set_menu_open(false);
        }
        self.save_media_position();
        let is_video = dfe_vfs::is_video_file(&disk_path);
        let playlist = media_playlist(&disk_path);
        let playlist_index = playlist
            .iter()
            .position(|item| item.eq_ignore_ascii_case(&disk_path.to_string_lossy()))
            .unwrap_or(0);
        if !is_video {
            media_engine::exit_fullscreen();
            media_engine::hide_video();
        }
        let settings = &self.settings.player;
        let start_at = if settings.remember_position {
            self.settings
                .media_position(&disk_path.to_string_lossy())
                .filter(|seconds| *seconds > 3.0)
        } else {
            None
        };
        let volume = settings.volume;
        let muted = settings.muted;
        let settings_open = self.media.as_ref().is_some_and(|media| media.settings_open);
        let fullscreen = is_video && self.media.as_ref().is_some_and(|media| media.fullscreen);
        let autoplay = self.settings.player.autoplay;
        let result = media_engine::play(&disk_path, start_at, volume, muted);
        let (mut state, error) = match result {
            Ok(()) => {
                media_engine::set_hdr(
                    &self.settings.player.hdr_mode,
                    &self.settings.player.tone_mapping,
                );
                media_engine::apply_subtitles(
                    self.settings.player.subtitles,
                    self.settings.player.subtitle_size,
                    self.settings.player.subtitle_delay_ms,
                );
                (media_engine::state().unwrap_or_default(), None)
            }
            Err(error) => (PlaybackState::default(), Some(error)),
        };
        if error.is_none() && !autoplay {
            media_engine::set_playing(false);
            state.playing = false;
        }
        // Settings may be open from the last file: keep the video window hidden
        // so it does not cover the panel.
        if settings_open && error.is_none() {
            media_engine::hide_video();
        }
        self.media = Some(MediaPlayerUi {
            path: disk_path.to_string_lossy().to_string(),
            name: disk_path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| disk_path.to_string_lossy().to_string()),
            is_video,
            cover: None,
            waveform: None,
            settings_open,
            fullscreen,
            playlist,
            playlist_index,
            error,
            state,
            track_menu: None,
        });
        self.settings
            .remember_media(&self.media.as_ref().unwrap().path);
        dfe_vfs::settings::save(&self.settings);
        if self.page != crate::app::AppPage::Media {
            self.set_page(crate::app::AppPage::Media, cx);
        }
        self.start_media_tick(cx);
        self.start_media_metadata(&disk_path, is_video, cx);
        cx.notify();
    }

    /// True when the selected row is an audio or video file.
    pub(crate) fn can_play_selected_media(&self) -> bool {
        self.selected_entry()
            .is_some_and(|entry| dfe_vfs::is_media_file(Path::new(&entry.path)))
    }

    /// Context menu / keyboard: play the selected row in the Media Engine.
    pub(crate) fn play_media_selected(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry().cloned() else {
            self.notice = Some("Select an audio or video file to play".to_string());
            cx.notify();
            return;
        };
        if !dfe_vfs::is_media_file(Path::new(&entry.path)) {
            self.notice = Some("Not an audio or video file".to_string());
            cx.notify();
            return;
        }
        self.open_media_file(entry.path, cx);
    }

    fn start_media_metadata(&mut self, path: &Path, is_video: bool, cx: &mut Context<Self>) {
        let path = path.to_path_buf();
        let generation = self.media_generation;
        let want_waveform = self.settings.player.show_waveform;
        let want_cover = !is_video;
        self.media_task = Some(cx.spawn(async move |this, cx| {
            let (waveform, cover) = cx
                .background_spawn(async move {
                    let waveform = if want_waveform {
                        dfe_vfs::waveform(&path, WAVE_BARS)
                    } else {
                        None
                    };
                    let cover = if want_cover {
                        dfe_vfs::shell_thumbnail(&path).ok()
                    } else {
                        None
                    };
                    (waveform, cover)
                })
                .await;
            this.update(cx, |this, cx| {
                if this.media_generation != generation {
                    return;
                }
                let Some(media) = this.media.as_mut() else {
                    return;
                };
                if let Some(peaks) = waveform {
                    media.waveform = Some(Arc::new(peaks));
                }
                if let Some(cover) = cover {
                    if let Ok(image) = super::quick_look::preview_render_image(cover) {
                        media.cover = Some(image);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn start_media_tick(&mut self, cx: &mut Context<Self>) {
        self.media_generation += 1;
        let generation = self.media_generation;
        self.media_tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    if this.media_generation != generation {
                        return false;
                    }
                    let step = this.settings.player.wheel_step();
                    let loop_file = this.settings.player.loop_file;
                    let mut changed = false;
                    for event in media_engine::take_events() {
                        match event {
                            MediaEvent::TogglePlay => this.media_toggle_play(cx),
                            MediaEvent::WheelBack => {
                                media_engine::seek_by(-step);
                                changed = true;
                            }
                            MediaEvent::WheelForward => {
                                media_engine::seek_by(step);
                                changed = true;
                            }
                            MediaEvent::PipRestore => {
                                media_engine::exit_pip();
                                changed = true;
                            }
                            MediaEvent::PipClose => {
                                media_engine::exit_pip();
                                if this.page == crate::app::AppPage::Media {
                                    changed = true;
                                } else {
                                    this.stop_media_playback();
                                    cx.notify();
                                    return false;
                                }
                            }
                            MediaEvent::FullscreenExit => {
                                media_engine::exit_fullscreen();
                                if let Some(media) = this.media.as_mut() {
                                    media.fullscreen = false;
                                }
                                changed = true;
                            }
                            MediaEvent::StopPlayback => {
                                media_engine::exit_fullscreen();
                                this.stop_media_playback();
                                cx.notify();
                                return false;
                            }
                            MediaEvent::Previous => this.media_step(false, cx),
                            MediaEvent::Next => this.media_step(true, cx),
                            MediaEvent::VolumeChanged(volume, muted) => {
                                this.settings.player.volume = volume;
                                this.settings.player.muted = muted;
                                dfe_vfs::settings::save(&this.settings);
                                changed = true;
                            }
                            MediaEvent::DropPaths(paths) => {
                                this.handle_media_drop(paths, cx);
                                changed = true;
                            }
                            MediaEvent::ContextMenu { screen_x, screen_y } => {
                                let (ox, oy, scale) = WINDOW_METRICS
                                    .lock()
                                    .map(|guard| *guard)
                                    .unwrap_or((0., 0., 1.));
                                let x = (screen_x as f32 - ox) / scale.max(0.1);
                                let y = (screen_y as f32 - oy) / scale.max(0.1);
                                this.open_track_menu(x, y, TrackMenuPage::Root, true, cx);
                                changed = true;
                            }
                        }
                    }
                    let new_state = media_engine::state();
                    let Some(media) = this.media.as_mut() else {
                        return false;
                    };
                    if let Some(state) = new_state {
                        if state.ended && media.state.playing {
                            if loop_file {
                                media_engine::seek(0.0);
                                media_engine::set_playing(true);
                            } else {
                                media_engine::set_playing(false);
                                this.settings.set_media_position(&media.path, None);
                                dfe_vfs::settings::save(&this.settings);
                            }
                            changed = true;
                        }
                        let moved = (state.position - media.state.position).abs() > 0.04;
                        let switched = state.playing != media.state.playing
                            || state.pip != media.state.pip
                            || state.ended != media.state.ended
                            || (state.duration - media.state.duration).abs() > 0.5;
                        media.state = state;
                        if moved || switched {
                            changed = true;
                        }
                    }
                    if changed {
                        cx.notify();
                    }
                    true
                });
                if !alive.unwrap_or(false) {
                    break;
                }
            }
        }));
    }

    fn save_media_position(&mut self) {
        if !self.settings.player.remember_position {
            return;
        }
        let Some(media) = self.media.as_ref() else {
            return;
        };
        let position = media.state.position;
        let duration = media.state.duration;
        let path = media.path.clone();
        if duration > 30.0 && position > 3.0 && position < duration - 3.0 {
            self.settings.set_media_position(&path, Some(position));
        } else {
            self.settings.set_media_position(&path, None);
        }
    }

    pub(crate) fn media_toggle_play(&mut self, cx: &mut Context<Self>) {
        let Some(media) = self.media.as_ref() else {
            return;
        };
        if media.state.ended {
            media_engine::seek(0.0);
            media_engine::set_playing(true);
        } else {
            media_engine::toggle();
        }
        if let Some(state) = media_engine::state() {
            if let Some(media) = self.media.as_mut() {
                media.state = state;
            }
        }
        cx.notify();
    }

    pub(crate) fn media_seek_by(&mut self, delta: f64, cx: &mut Context<Self>) {
        if self.media.is_none() {
            return;
        }
        media_engine::seek_by(delta);
        if let Some(state) = media_engine::state() {
            if let Some(media) = self.media.as_mut() {
                media.state = state;
            }
        }
        cx.notify();
    }

    fn stop_media_playback(&mut self) {
        media_engine::exit_fullscreen();
        self.save_media_position();
        dfe_vfs::settings::save(&self.settings);
        self.media_generation += 1;
        self.media_tick = None;
        self.media = None;
        media_engine::stop();
    }

    fn exit_media_fullscreen(&mut self) {
        media_engine::exit_fullscreen();
        if let Some(media) = self.media.as_mut() {
            media.fullscreen = false;
        }
    }

    pub(crate) fn toggle_media_fullscreen(&mut self, cx: &mut Context<Self>) {
        let Some(media) = self.media.as_mut() else {
            return;
        };
        if !media.is_video {
            return;
        }
        let want = !media.fullscreen;
        if want {
            if media_engine::is_pip() {
                media_engine::exit_pip();
            }
            media_engine::enter_fullscreen();
        } else {
            media_engine::exit_fullscreen();
        }
        media.fullscreen = want;
        if let Some(state) = media_engine::state() {
            if let Some(media) = self.media.as_mut() {
                media.state = state;
            }
        }
        cx.notify();
    }

    pub(crate) fn media_stop(&mut self, cx: &mut Context<Self>) {
        self.exit_media_fullscreen();
        self.stop_media_playback();
        cx.notify();
    }

    pub(crate) fn media_play_index(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(path) = self
            .media
            .as_ref()
            .and_then(|media| media.playlist.get(index).cloned())
        else {
            return;
        };
        self.open_media_file(path, cx);
    }

    pub(crate) fn media_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(media) = self.media.as_ref() else {
            return;
        };
        if media.playlist.is_empty() {
            return;
        }
        let count = media.playlist.len();
        let index = if forward {
            (media.playlist_index + 1) % count
        } else {
            (media.playlist_index + count - 1) % count
        };
        self.media_play_index(index, cx);
    }

    pub(crate) fn media_enter_pip(&mut self, cx: &mut Context<Self>) {
        if !self.media.as_ref().is_some_and(|media| media.is_video) {
            return;
        }
        if media_engine::is_pip() {
            media_engine::exit_pip();
        } else {
            if self.media.as_ref().is_some_and(|media| media.fullscreen) {
                self.exit_media_fullscreen();
            }
            media_engine::enter_pip(self.settings.player.pip_on_top);
        }
        if let Some(state) = media_engine::state() {
            if let Some(media) = self.media.as_mut() {
                media.state = state;
            }
        }
        cx.notify();
    }

    fn change_player_setting(
        &mut self,
        _cx: &mut Context<Self>,
        change: impl FnOnce(&mut dfe_vfs::settings::PlayerSettings),
    ) {
        change(&mut self.settings.player);
        dfe_vfs::settings::save(&self.settings);
        media_engine::set_sound(self.settings.player.volume, self.settings.player.muted);
        media_engine::set_hdr(
            &self.settings.player.hdr_mode,
            &self.settings.player.tone_mapping,
        );
        media_engine::apply_subtitles(
            self.settings.player.subtitles,
            self.settings.player.subtitle_size,
            self.settings.player.subtitle_delay_ms,
        );
    }

    /// Handle files dropped onto the media page or the video window: subtitle
    /// files are added to the current playback, media files open in the player.
    pub(crate) fn handle_media_drop(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        for path in paths {
            let ext = path
                .extension()
                .map(|ext| ext.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let is_subtitle = matches!(ext.as_str(), "srt" | "ass" | "ssa" | "vtt" | "sub" | "lrc");
            if is_subtitle {
                if self.media.is_none() {
                    self.notice = Some("Open a video before adding subtitles".to_string());
                    continue;
                }
                match media_engine::add_subtitle(&path) {
                    Ok(()) => {
                        self.settings.player.subtitles = true;
                        dfe_vfs::settings::save(&self.settings);
                        media_engine::apply_subtitles(
                            self.settings.player.subtitles,
                            self.settings.player.subtitle_size,
                            self.settings.player.subtitle_delay_ms,
                        );
                        self.notice = Some(format!(
                            "Subtitle added: {}",
                            path.file_name()
                                .map(|name| name.to_string_lossy().to_string())
                                .unwrap_or_default()
                        ));
                    }
                    Err(error) => {
                        self.notice = Some(format!("Could not load subtitle: {error}"));
                    }
                }
            } else if dfe_vfs::is_media_file(&path) {
                self.open_media_file(path.to_string_lossy().to_string(), cx);
                break;
            } else {
                self.notice = Some("Drop a subtitle (.srt/.ass/.vtt) or a media file".to_string());
            }
        }
        cx.notify();
    }

    /// Open the themed audio/subtitle menu. `root_visible` shows the root
    /// panel with a flyout; false shows the track list panel only.
    fn open_track_menu(
        &mut self,
        x: f32,
        y: f32,
        page: TrackMenuPage,
        root_visible: bool,
        cx: &mut Context<Self>,
    ) {
        if self.media.is_none() {
            return;
        }
        let audio = media_engine::list_tracks("audio");
        let subtitles = media_engine::list_tracks("subtitle");
        if let Some(media) = self.media.as_mut() {
            media.track_menu = Some(TrackMenuUi {
                x,
                y,
                page,
                root_visible,
                audio,
                subtitles,
            });
        }
        // The video is a native window above the page; hide it while the menu
        // is open so the GPUI menu is visible.
        media_engine::set_menu_open(true);
        cx.notify();
    }

    pub(crate) fn close_track_menu(&mut self, cx: &mut Context<Self>) {
        let was_open = self
            .media
            .as_mut()
            .and_then(|media| media.track_menu.take())
            .is_some();
        if was_open {
            media_engine::set_menu_open(false);
            cx.notify();
        }
    }

    fn set_track_menu_page(&mut self, page: TrackMenuPage, cx: &mut Context<Self>) {
        if let Some(menu) = self
            .media
            .as_mut()
            .and_then(|media| media.track_menu.as_mut())
        {
            menu.page = page;
        }
        cx.notify();
    }

    fn choose_audio_track(&mut self, id: String, cx: &mut Context<Self>) {
        media_engine::select_audio(&id);
        self.close_track_menu(cx);
    }

    fn choose_subtitle_track(&mut self, id: String, cx: &mut Context<Self>) {
        media_engine::select_subtitle(&id);
        if id != "no" {
            self.settings.player.subtitles = true;
            dfe_vfs::settings::save(&self.settings);
            media_engine::apply_subtitles(
                true,
                self.settings.player.subtitle_size,
                self.settings.player.subtitle_delay_ms,
            );
        }
        self.close_track_menu(cx);
    }

    fn track_menu_row(
        &mut self,
        id: SharedString,
        label: String,
        icon: &'static [u8],
        selected: bool,
        trailing: Option<&'static [u8]>,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let marker = if selected {
            icons::icon(icons::CHECK, 14., theme::accent()).into_any_element()
        } else {
            icons::icon(icon, 14., theme::muted()).into_any_element()
        };
        div()
            .id(id)
            .h(px(30.))
            .px_2()
            .rounded(px(theme::RADIUS_SM))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_size(px(theme::FONT_UI))
            .text_color(rgb(theme::text_soft()))
            .hover(|style| style.bg(rgba(theme::hover())))
            .active(|style| style.opacity(0.8))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| on_click(this, cx)))
            .child(marker)
            .child(div().flex_1().min_w_0().truncate().child(label))
            .when_some(trailing, |row, trailing| {
                row.child(icons::icon(trailing, 13., theme::faint()))
            })
    }

    /// The app-styled right-click menu for the player (audio/subtitle tracks).
    pub(crate) fn media_track_menu_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(menu) = self
            .media
            .as_ref()
            .and_then(|media| media.track_menu.clone())
        else {
            return div().id("media-track-empty");
        };
        let page = menu.page;
        let mut wrap = div().id("media-track-wrap").flex().relative();
        if menu.root_visible {
            let mut root = div()
                .id("media-track-root")
                .w(px(232.))
                .p_1()
                .rounded(px(theme::RADIUS_LG))
                .border_1()
                .border_color(rgba(theme::border_strong()))
                .bg(rgb(theme::popover()))
                .shadow_lg()
                .flex()
                .flex_col()
                .gap_0p5()
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()));
            root = root
                .child(self.track_menu_row(
                    SharedString::from("media-menu-play"),
                    "Play / Pause".to_string(),
                    icons::VIDEO,
                    false,
                    None,
                    |this, cx| {
                        this.media_toggle_play(cx);
                        this.close_track_menu(cx);
                    },
                    cx,
                ))
                .child(self.track_menu_row(
                    SharedString::from("media-menu-stop"),
                    "Stop".to_string(),
                    icons::X,
                    false,
                    None,
                    |this, cx| {
                        media_engine::set_menu_open(false);
                        this.media_stop(cx);
                    },
                    cx,
                ))
                .child(menu_divider())
                .child(self.track_menu_row(
                    SharedString::from("media-menu-audio"),
                    "Audio".to_string(),
                    icons::MUSIC,
                    page == TrackMenuPage::Audio,
                    Some(icons::CHEVRON_RIGHT),
                    |this, cx| this.set_track_menu_page(TrackMenuPage::Audio, cx),
                    cx,
                ))
                .child(self.track_menu_row(
                    SharedString::from("media-menu-subtitles"),
                    "Subtitles".to_string(),
                    icons::LIST,
                    page == TrackMenuPage::Subtitles,
                    Some(icons::CHEVRON_RIGHT),
                    |this, cx| this.set_track_menu_page(TrackMenuPage::Subtitles, cx),
                    cx,
                ))
                .child(menu_divider())
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::faint()))
                        .whitespace_normal()
                        .child("Drop an .srt / .ass / .vtt file here to add subtitles"),
                );
            wrap = wrap.child(root);
        }
        if page != TrackMenuPage::Root {
            let mut list = div()
                .id("media-track-list")
                .flex()
                .flex_col()
                .gap_0p5()
                .max_h(px(440.))
                .overflow_y_scroll()
                .scrollbar_width(px(8.));
            if page == TrackMenuPage::Audio {
                if menu.audio.is_empty() {
                    list = list.child(track_menu_empty("No audio tracks found"));
                }
                for (index, track) in menu.audio.iter().enumerate() {
                    let id = track.id.clone();
                    list = list.child(self.track_menu_row(
                        SharedString::from(format!("media-audio-{index}")),
                        track.label.clone(),
                        icons::MUSIC,
                        track.selected,
                        None,
                        move |this, cx| this.choose_audio_track(id.clone(), cx),
                        cx,
                    ));
                }
            } else {
                let none_selected = !menu.subtitles.iter().any(|track| track.selected);
                list = list.child(self.track_menu_row(
                    SharedString::from("media-sub-off"),
                    "Off".to_string(),
                    icons::EYE_OFF,
                    none_selected,
                    None,
                    |this, cx| this.choose_subtitle_track("no".to_string(), cx),
                    cx,
                ));
                if menu.subtitles.is_empty() {
                    list = list.child(track_menu_empty("No subtitle tracks found"));
                }
                for (index, track) in menu.subtitles.iter().enumerate() {
                    let id = track.id.clone();
                    list = list.child(self.track_menu_row(
                        SharedString::from(format!("media-sub-{index}")),
                        track.label.clone(),
                        icons::LIST,
                        track.selected,
                        None,
                        move |this, cx| this.choose_subtitle_track(id.clone(), cx),
                        cx,
                    ));
                }
            }
            let mut submenu = div()
                .id("media-track-submenu")
                .w(px(272.))
                .p_1()
                .rounded(px(theme::RADIUS_LG))
                .border_1()
                .border_color(rgba(theme::border_strong()))
                .bg(rgb(theme::popover()))
                .shadow_lg()
                .flex()
                .flex_col()
                .gap_0p5()
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()));
            if menu.root_visible {
                submenu = submenu.absolute().left(px(226.)).top(px(-4.)).w(px(296.));
            }
            wrap = wrap.child(submenu.child(list));
        }
        div()
            .id("media-track-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_track_menu(cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &MouseDownEvent, _, cx| this.close_track_menu(cx)),
            )
            .child(
                anchored()
                    .position(point(px(menu.x.max(8.)), px(menu.y.max(8.))))
                    .snap_to_window()
                    .child(wrap),
            )
    }

    pub(crate) fn media_view(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        remember_window(window);
        let pip = media_engine::is_pip();
        let settings_open = self.media.as_ref().is_some_and(|media| media.settings_open);
        let header = self.media_header(cx);
        let body: AnyElement = if settings_open {
            self.media_settings_panel(cx)
        } else if self.media.is_none() {
            self.media_empty_state(cx)
        } else {
            self.media_body(pip, cx)
        };
        let weak = cx.weak_entity();
        div()
            .id("media-page")
            .size_full()
            .flex()
            .flex_col()
            .on_drop::<gpui::ExternalPaths>(move |paths, _window, cx| {
                let dropped = paths.paths().to_vec();
                let _ = weak.update(cx, |this, cx| this.handle_media_drop(dropped, cx));
            })
            .child(header)
            .child(div().flex_1().min_h_0().flex().flex_row().child(body))
            .into_any_element()
    }

    fn media_header(&mut self, cx: &mut Context<Self>) -> Div {
        let title = self
            .media
            .as_ref()
            .map(|media| media.name.clone())
            .unwrap_or_else(|| "Media Engine".to_string());
        let state_label = match self.media.as_ref().map(|media| media.state) {
            Some(state) if state.pip => "Picture in picture",
            Some(state) if state.playing => "Playing",
            Some(_) => "Paused",
            None => "Ready",
        };
        div()
            .h(px(58.))
            .flex_none()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .border_b_1()
            .border_color(rgba(theme::border_soft()))
            .child(icons::icon(icons::CLAPPERBOARD, 20., theme::accent()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(theme::FONT_LABEL))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::text()))
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(theme::muted()))
                            .child(format!("Media Engine · {state_label}")),
                    ),
            )
            .when(self.media.is_some(), |header| {
                let settings_open = self.media.as_ref().is_some_and(|media| media.settings_open);
                let fullscreen = self.media.as_ref().is_some_and(|media| media.fullscreen);
                let pip = self.media.as_ref().is_some_and(|media| media.state.pip)
                    || media_engine::is_pip();
                let is_video = self.media.as_ref().is_some_and(|media| media.is_video);
                let show_playlist = self.settings.player.show_playlist;
                header
                    .child(
                        ui_pill("media-playlist-toggle", "Playlist", icons::PANEL_RIGHT)
                            .when(show_playlist, |button| {
                                button.bg(rgba(theme::accent_wash()))
                            })
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.settings.player.show_playlist =
                                    !this.settings.player.show_playlist;
                                dfe_vfs::settings::save(&this.settings);
                                cx.notify();
                            })),
                    )
                    .child(
                        ui_pill("media-audio-tracks", "Audio", icons::MUSIC).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &MouseDownEvent, _, cx| {
                                let x = f32::from(event.position.x);
                                let y = f32::from(event.position.y);
                                this.open_track_menu(x, y, TrackMenuPage::Audio, false, cx);
                            }),
                        ),
                    )
                    .child(
                        ui_pill("media-subtitle-tracks", "Subtitles", icons::LIST).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &MouseDownEvent, _, cx| {
                                let x = f32::from(event.position.x);
                                let y = f32::from(event.position.y);
                                this.open_track_menu(x, y, TrackMenuPage::Subtitles, false, cx);
                            }),
                        ),
                    )
                    .child(
                        ui_pill("media-settings-toggle", "Settings", icons::LIST)
                            .when(settings_open, |button| {
                                button.bg(rgba(theme::accent_wash()))
                            })
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                let open = if let Some(media) = this.media.as_mut() {
                                    media.settings_open = !media.settings_open;
                                    media.settings_open
                                } else {
                                    false
                                };
                                // The video is a native child window drawn above the
                                // page; hide it so the Settings panel is visible.
                                if open {
                                    media_engine::hide_video();
                                }
                                cx.notify();
                            })),
                    )
                    .when(is_video, |header| {
                        header.child(
                            ui_pill(
                                "media-fullscreen",
                                if fullscreen {
                                    "Exit full"
                                } else {
                                    "Fullscreen"
                                },
                                icons::MONITOR,
                            )
                            .when(fullscreen, |button| button.bg(rgba(theme::accent_wash())))
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.toggle_media_fullscreen(cx);
                                },
                            )),
                        )
                    })
                    .child(
                        ui_pill("media-pip", "PiP", icons::EXTERNAL_LINK)
                            .when(pip, |button| button.bg(rgba(theme::accent_wash())))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.media_enter_pip(cx);
                            })),
                    )
                    .child(
                        ui_pill("media-stop", "Stop", icons::X).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.media_stop(cx)),
                        ),
                    )
            })
    }

    fn media_empty_state(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let recent = self.settings.recent_media.clone();
        let mut column = div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .p_8()
            .child(
                div()
                    .size(px(72.))
                    .rounded(px(theme::RADIUS_XL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgba(theme::accent_wash()))
                    .child(icons::icon(icons::CLAPPERBOARD, 34., theme::accent())),
            )
            .child(
                div()
                    .text_size(px(theme::FONT_TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::text()))
                    .child("Media Engine"),
            )
            .child(
                div()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::muted()))
                    .child("Double-click any audio or video file in Explorer to play it here. Scroll up rewinds, scroll down forwards."),
            );
        if !recent.is_empty() {
            let mut list = div().flex().flex_col().gap_1().w(px(460.)).pt_4();
            list = list.child(
                div()
                    .text_size(px(theme::FONT_LABEL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::muted()))
                    .pb_1()
                    .child("Recently played"),
            );
            for path in recent.into_iter().take(8) {
                let name = Path::new(&path)
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.clone());
                let open = path.clone();
                list = list.child(
                    div()
                        .id(gpui::ElementId::Name(format!("media-recent-{path}").into()))
                        .h(px(30.))
                        .px_2()
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::text_soft()))
                        .hover(|style| style.bg(rgba(theme::hover())))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_media_file(open.clone(), cx);
                        }))
                        .child(icons::icon(icons::MUSIC, 13., theme::muted()))
                        .child(div().flex_1().min_w_0().truncate().child(name)),
                );
            }
            column = column.child(list);
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .child(column)
            .into_any_element()
    }

    fn media_body(&mut self, pip: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(media) = self.media.as_ref() else {
            return div().into_any_element();
        };
        let is_video = media.is_video;
        let fullscreen = media.fullscreen;
        let error = media.error.clone();
        let state = media.state;
        let waveform = media.waveform.clone();
        let cover = media.cover.clone();
        let path = media.path.clone();
        let name = media.name.clone();
        let playlist = media.playlist.clone();
        let playlist_index = media.playlist_index;
        let show_waveform = self.settings.player.show_waveform;
        let show_playlist = self.settings.player.show_playlist && !fullscreen;
        let volume = self.settings.player.volume;
        let muted = self.settings.player.muted;
        let duration = state.duration.max(0.0);
        let position = state.position.clamp(0.0, duration.max(state.position));
        let fraction = if duration > 0.0 {
            (position / duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let mut column = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .p_4()
            .gap_3();
        if let Some(error) = error {
            column = column.child(
                div()
                    .rounded(px(theme::RADIUS_MD))
                    .border_1()
                    .border_color(rgba(theme::rose()))
                    .bg(rgba(0x1e1f260d))
                    .px_3()
                    .py_2()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::rose()))
                    .child(format!("Playback error: {error}")),
            );
        }

        if is_video && !pip {
            let area = div()
                .id("media-video-area")
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .rounded(px(theme::RADIUS_MD))
                .overflow_hidden()
                .bg(rgb(0x101116))
                .border_1()
                .border_color(rgba(theme::border()))
                .on_prepaint(move |payload, window, _cx| {
                    remember_window(window);
                    let scale = window.scale_factor();
                    let bounds = payload.bounds;
                    let rect = VideoRect {
                        x: (f32::from(bounds.origin.x) * scale).round() as i32,
                        y: (f32::from(bounds.origin.y) * scale).round() as i32,
                        width: (f32::from(bounds.size.width) * scale).round() as i32,
                        height: (f32::from(bounds.size.height) * scale).round() as i32,
                    };
                    media_engine::set_video_rect(rect, true);
                });
            column = column.child(area);
        } else if is_video && pip {
            column = column.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .rounded(px(theme::RADIUS_MD))
                    .bg(rgb(0x101116))
                    .child(icons::icon(icons::VIDEO, 42., theme::accent_soft()))
                    .child(
                        div()
                            .text_size(px(theme::FONT_TITLE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::text()))
                            .child("Playing in picture-in-picture"),
                    )
                    .child(
                        div()
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::muted()))
                            .child("Double-click the small window to bring the video back."),
                    )
                    .child(
                        ui_pill("media-pip-return", "Return to window", icons::EXTERNAL_LINK)
                            .on_click(cx.listener(|_this, _: &ClickEvent, _, cx| {
                                media_engine::exit_pip();
                                cx.notify();
                            })),
                    ),
            );
        } else {
            // Audio: cover art card with the file name and waveform.
            let mut card = div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .rounded(px(theme::RADIUS_LG))
                .bg(rgba(theme::border_soft()))
                .border_1()
                .border_color(rgba(theme::border()));
            match cover {
                Some(image) => {
                    card = card.child(
                        img(image)
                            .w(px(220.))
                            .h(px(220.))
                            .rounded(px(theme::RADIUS_LG)),
                    );
                }
                None => {
                    card = card.child(
                        div()
                            .size(px(150.))
                            .rounded(px(theme::RADIUS_XL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgba(theme::accent_wash()))
                            .child(icons::icon(icons::MUSIC, 64., theme::accent())),
                    );
                }
            }
            card = card
                .child(
                    div()
                        .text_size(px(theme::FONT_TITLE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::text()))
                        .child(name.clone()),
                )
                .child(
                    div()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::faint()))
                        .child(path.clone()),
                );
            column = column.child(card);
        }

        // --- waveform / seek bar -------------------------------------------
        let mut bars = div()
            .id("media-seek")
            .relative()
            .flex_none()
            .h(px(46.))
            .w_full()
            .flex()
            .items_end()
            .gap(px(1.))
            .cursor_pointer()
            .on_prepaint(move |payload, _window, _cx| {
                let bounds = payload.bounds;
                if let Ok(mut guard) = SEEK_BOUNDS.lock() {
                    *guard = (
                        f32::from(bounds.origin.x),
                        f32::from(bounds.size.width),
                        f32::from(bounds.origin.y),
                        f32::from(bounds.size.height),
                    );
                }
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let (left, width, _, _) = SEEK_BOUNDS
                        .lock()
                        .map(|guard| *guard)
                        .unwrap_or((0., 0., 0., 0.));
                    if width <= 1.0 {
                        return;
                    }
                    let current_duration = this
                        .media
                        .as_ref()
                        .map(|media| media.state.duration)
                        .unwrap_or(0.0);
                    if current_duration <= 0.0 {
                        return;
                    }
                    let relative = ((f32::from(event.position.x) - left) / width).clamp(0.0, 1.0);
                    media_engine::seek(f64::from(relative) * current_duration);
                    if let Some(state) = media_engine::state() {
                        if let Some(media) = this.media.as_mut() {
                            media.state = state;
                        }
                    }
                    cx.notify();
                }),
            );
        if let Some(peaks) = waveform.as_ref().filter(|_| show_waveform) {
            let played_bars = (fraction * WAVE_BARS as f32).round() as usize;
            for (index, peak) in peaks.iter().enumerate() {
                let height = (peak.clamp(0.0, 1.0) * 38.0).max(2.0);
                bars = bars.child(
                    div()
                        .flex_1()
                        .h(px(height))
                        .rounded(px(1.))
                        .bg(rgb(if index <= played_bars {
                            theme::accent()
                        } else {
                            theme::slate()
                        }))
                        .when(index > played_bars, |bar| bar.opacity(0.35)),
                );
            }
        } else {
            let track = div()
                .relative()
                .flex_1()
                .h(px(6.))
                .rounded_full()
                .bg(rgba(theme::border()))
                .child(
                    div()
                        .h_full()
                        .w(px(fraction * 600.))
                        .max_w_full()
                        .rounded_full()
                        .bg(rgb(theme::accent())),
                );
            bars = bars.child(track);
        }
        column = column.child(bars);

        // --- transport row --------------------------------------------------
        let transport = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .child(
                ui_pill("media-prev", "⏮", icons::ARROW_LEFT).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| this.media_step(false, cx)),
                ),
            )
            .child(
                ui_pill(
                    "media-back",
                    &format!("-{}s", format_step(step_of(&self.settings.player))),
                    icons::ROTATE_CW,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.media_seek_by(-step_of(&this.settings.player), cx)
                })),
            )
            .child(
                ui_pill(
                    "media-play",
                    if state.playing { "Pause" } else { "Play" },
                    icons::VIDEO,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.media_toggle_play(cx))),
            )
            .child(
                ui_pill(
                    "media-forward",
                    &format!("+{}s", format_step(step_of(&self.settings.player))),
                    icons::ROTATE_CW,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.media_seek_by(step_of(&this.settings.player), cx)
                })),
            )
            .child(
                ui_pill("media-next", "⏭", icons::ARROW_RIGHT)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.media_step(true, cx))),
            )
            .child(
                div()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::text_soft()))
                    .child(format!(
                        "{} / {}",
                        format_clock(position),
                        format_clock(duration)
                    )),
            )
            .child(div().flex_1())
            .child(
                ui_pill("media-vol-down", "−", icons::MUSIC).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.change_player_setting(cx, |settings| {
                            settings.volume = (settings.volume - 0.1).clamp(0.0, 1.0);
                        });
                        cx.notify();
                    },
                )),
            )
            .child(
                div()
                    .min_w(px(42.))
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::muted()))
                    .child(if muted {
                        "Muted".to_string()
                    } else {
                        format!("{:.0}%", volume * 100.0)
                    }),
            )
            .child(
                ui_pill("media-vol-up", "+", icons::MUSIC).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.change_player_setting(cx, |settings| {
                            settings.muted = false;
                            settings.volume = (settings.volume + 0.1).clamp(0.0, 1.0);
                        });
                        cx.notify();
                    },
                )),
            )
            .child(
                ui_pill(
                    "media-mute",
                    if muted { "Unmute" } else { "Mute" },
                    icons::MUSIC,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.change_player_setting(cx, |settings| {
                        settings.muted = !settings.muted;
                    });
                    cx.notify();
                })),
            );
        column = column.child(transport);

        // --- playlist -------------------------------------------------------
        let list = div()
            .w(px(250.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(rgba(theme::border_soft()))
            .child(
                div()
                    .h(px(36.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px_3()
                    .border_b_1()
                    .border_color(rgba(theme::border_soft()))
                    .text_size(px(theme::FONT_LABEL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::muted()))
                    .child(format!("Playlist · {}", playlist.len())),
            )
            .child(
                div()
                    .id("media-playlist")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .scrollbar_width(px(8.))
                    .p_1()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .children(playlist.iter().enumerate().take(400).map(|(index, item)| {
                        let label = Path::new(item)
                            .file_name()
                            .map(|name| name.to_string_lossy().to_string())
                            .unwrap_or_else(|| item.clone());
                        let current = index == playlist_index;
                        div()
                            .id(gpui::ElementId::Name(format!("media-item-{index}").into()))
                            .h(px(28.))
                            .px_2()
                            .rounded(px(theme::RADIUS_SM))
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .text_size(px(theme::FONT_TINY))
                            .text_color(rgb(if current {
                                theme::accent_soft()
                            } else {
                                theme::text_soft()
                            }))
                            .when(current, |row| row.bg(rgba(theme::accent_wash())))
                            .when(!current, |row| {
                                row.hover(|style| style.bg(rgba(theme::hover())))
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.media_play_index(index, cx);
                            }))
                            .child(icons::icon(
                                if current { icons::VIDEO } else { icons::MUSIC },
                                12.,
                                if current {
                                    theme::accent()
                                } else {
                                    theme::faint()
                                },
                            ))
                            .child(div().flex_1().min_w_0().truncate().child(label))
                    })),
            );

        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_row()
            .child(column)
            .when(show_playlist, |row| row.child(list))
            .into_any_element()
    }

    fn media_settings_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let player = self.settings.player.clone();
        let step = format_step(player.wheel_step());
        let mut column = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .max_w(px(760.));

        // Wheel seek step
        column = column.child(setting_row(
            "Mouse wheel seek",
            "Scroll up rewinds, scroll down forwards. Default 5 seconds.",
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(chip_button(
                    "media-step-1",
                    "1s",
                    player.wheel_seek_seconds == 1.0,
                    cx,
                    |settings| {
                        settings.wheel_seek_seconds = 1.0;
                    },
                ))
                .child(chip_button(
                    "media-step-3",
                    "3s",
                    player.wheel_seek_seconds == 3.0,
                    cx,
                    |settings| {
                        settings.wheel_seek_seconds = 3.0;
                    },
                ))
                .child(chip_button(
                    "media-step-5",
                    "5s",
                    player.wheel_seek_seconds == 5.0,
                    cx,
                    |settings| {
                        settings.wheel_seek_seconds = 5.0;
                    },
                ))
                .child(chip_button(
                    "media-step-10",
                    "10s",
                    player.wheel_seek_seconds == 10.0,
                    cx,
                    |settings| {
                        settings.wheel_seek_seconds = 10.0;
                    },
                ))
                .child(chip_button(
                    "media-step-30",
                    "30s",
                    player.wheel_seek_seconds == 30.0,
                    cx,
                    |settings| {
                        settings.wheel_seek_seconds = 30.0;
                    },
                ))
                .child(
                    div()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::muted()))
                        .child(format!("Current: {step}s")),
                )
                .into_any_element(),
        ));

        // Volume
        column =
            column.child(setting_row(
                "Volume",
                "Shared audio device, applied live.",
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        ui_pill("media-set-vol-down", "− 10%", icons::MUSIC).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.change_player_setting(cx, |settings| {
                                    settings.volume = (settings.volume - 0.1).clamp(0.0, 1.0);
                                });
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        div()
                            .min_w(px(64.))
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::text_soft()))
                            .child(format!("{:.0}%", player.volume * 100.0)),
                    )
                    .child(ui_pill("media-set-vol-up", "+ 10%", icons::MUSIC).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.change_player_setting(cx, |settings| {
                                settings.volume = (settings.volume + 0.1).clamp(0.0, 1.0);
                            });
                            cx.notify();
                        }),
                    ))
                    .child(chip_button(
                        "media-set-mute",
                        if player.muted { "Muted" } else { "Mute" },
                        player.muted,
                        cx,
                        |settings| {
                            settings.muted = !settings.muted;
                        },
                    ))
                    .into_any_element(),
            ));

        // Subtitles
        column = column.child(setting_row(
            "Subtitles",
            "Sidecar .srt, .vtt, .ass / .ssa next to the video, drawn under the picture.",
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(chip_button(
                    "media-subs-toggle",
                    if player.subtitles { "On" } else { "Off" },
                    player.subtitles,
                    cx,
                    |settings| settings.subtitles = !settings.subtitles,
                ))
                .child(chip_button(
                    "media-subs-smaller",
                    "A−",
                    false,
                    cx,
                    |settings| {
                        settings.subtitle_size =
                            settings.subtitle_size.saturating_sub(2).clamp(12, 44)
                    },
                ))
                .child(
                    div()
                        .min_w(px(54.))
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::text_soft()))
                        .child(format!("{} px", player.subtitle_size)),
                )
                .child(chip_button(
                    "media-subs-bigger",
                    "A+",
                    false,
                    cx,
                    |settings| settings.subtitle_size = (settings.subtitle_size + 2).clamp(12, 44),
                ))
                .child(chip_button(
                    "media-subs-delay-down",
                    "Delay −100 ms",
                    false,
                    cx,
                    |settings| settings.subtitle_delay_ms -= 100,
                ))
                .child(
                    div()
                        .min_w(px(74.))
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::text_soft()))
                        .child(format!("{} ms", player.subtitle_delay_ms)),
                )
                .child(chip_button(
                    "media-subs-delay-up",
                    "Delay +100 ms",
                    false,
                    cx,
                    |settings| settings.subtitle_delay_ms += 100,
                ))
                .into_any_element(),
        ));

        // HDR
        column = column.child(setting_row(
            "HDR",
            "Auto uses HDR when Windows HDR is on and tone maps to SDR otherwise. Tone map forces SDR output. Passthrough sends HDR as is.",
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(chip_button(
                    "media-hdr-auto",
                    "Auto",
                    player.hdr_mode == "auto",
                    cx,
                    |settings| settings.hdr_mode = "auto".to_string(),
                ))
                .child(chip_button(
                    "media-hdr-tonemap",
                    "Tone map SDR",
                    player.hdr_mode == "tonemap",
                    cx,
                    |settings| settings.hdr_mode = "tonemap".to_string(),
                ))
                .child(chip_button(
                    "media-hdr-passthrough",
                    "Passthrough",
                    player.hdr_mode == "passthrough",
                    cx,
                    |settings| settings.hdr_mode = "passthrough".to_string(),
                ))
                .child(
                    div()
                        .w(px(1.))
                        .h(px(18.))
                        .bg(rgba(theme::border()))
                        .into_any_element(),
                )
                .child(chip_button(
                    "media-tone-bt2390",
                    "BT.2390",
                    player.tone_mapping == "bt.2390",
                    cx,
                    |settings| settings.tone_mapping = "bt.2390".to_string(),
                ))
                .child(chip_button(
                    "media-tone-hable",
                    "Hable",
                    player.tone_mapping == "hable",
                    cx,
                    |settings| settings.tone_mapping = "hable".to_string(),
                ))
                .child(chip_button(
                    "media-tone-clip",
                    "Clip",
                    player.tone_mapping == "clip",
                    cx,
                    |settings| settings.tone_mapping = "clip".to_string(),
                ))
                .into_any_element(),
        ));

        // Playback behaviour
        column = column.child(setting_row(
            "Playback",
            "Loop the file, start playing when opened, remember where you stopped, and show the waveform timeline.",
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(chip_button(
                    "media-loop",
                    "Loop file",
                    player.loop_file,
                    cx,
                    |settings| settings.loop_file = !settings.loop_file,
                ))
                .child(chip_button(
                    "media-autoplay",
                    "Autoplay",
                    player.autoplay,
                    cx,
                    |settings| settings.autoplay = !settings.autoplay,
                ))
                .child(chip_button(
                    "media-remember",
                    "Remember position",
                    player.remember_position,
                    cx,
                    |settings| settings.remember_position = !settings.remember_position,
                ))
                .child(chip_button(
                    "media-waveform",
                    "Waveform scrubber",
                    player.show_waveform,
                    cx,
                    |settings| settings.show_waveform = !settings.show_waveform,
                ))
                .child(chip_button(
                    "media-pip-topmost",
                    "PiP on top",
                    player.pip_on_top,
                    cx,
                    |settings| settings.pip_on_top = !settings.pip_on_top,
                ))
                .into_any_element(),
        ));

        column = column.child(
            div()
                .text_size(px(theme::FONT_TINY))
                .text_color(rgb(theme::faint()))
                .child("Media Engine is the default player for audio and video in Explorer. Change it per file type from a file's Details panel (Opens with)."),
        );

        div()
            .id("media-settings")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scrollbar_width(px(8.))
            .child(column)
            .into_any_element()
    }
}

fn format_step(step: f64) -> String {
    if (step - step.round()).abs() < 0.01 {
        format!("{:.0}", step)
    } else {
        format!("{step:.1}")
    }
}

fn step_of(player: &dfe_vfs::settings::PlayerSettings) -> f64 {
    player.wheel_step()
}

fn ui_pill(id: &'static str, label: &str, icon: &'static [u8]) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(30.))
        .px_3()
        .rounded_full()
        .border_1()
        .border_color(rgba(theme::border()))
        .bg(rgb(theme::raised()))
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .text_size(px(theme::FONT_META))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme::text_soft()))
        .hover(|style| style.bg(rgb(theme::raised_hover())))
        .active(|style| style.opacity(0.8))
        .child(icons::icon(icon, 13., theme::accent_soft()))
        .child(label.to_string())
}

fn chip_button(
    id: &'static str,
    label: &str,
    active: bool,
    cx: &mut Context<ExplorerApp>,
    change: fn(&mut dfe_vfs::settings::PlayerSettings),
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(28.))
        .px_2()
        .rounded_full()
        .border_1()
        .border_color(rgba(if active {
            theme::accent()
        } else {
            theme::border()
        }))
        .when(active, |chip| chip.bg(rgba(theme::accent_wash())))
        .flex()
        .items_center()
        .cursor_pointer()
        .text_size(px(theme::FONT_TINY))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(if active {
            theme::accent_soft()
        } else {
            theme::text_soft()
        }))
        .hover(|style| style.bg(rgba(theme::hover())))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.change_player_setting(cx, change);
            cx.notify();
        }))
        .child(label.to_string())
}

fn setting_row(title: &str, hint: &str, control: AnyElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded(px(theme::RADIUS_MD))
        .border_1()
        .border_color(rgba(theme::border_soft()))
        .bg(rgb(theme::raised()))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_size(px(theme::FONT_UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::text()))
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_size(px(theme::FONT_TINY))
                        .text_color(rgb(theme::muted()))
                        .child(hint.to_string()),
                ),
        )
        .child(control)
}
