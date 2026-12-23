//! The tabbed Properties sheet: General, Shortcut, Compatibility, Security,
//! Details, Digital signatures, Sharing, Customize and Hashes.
//!
//! Everything shown here comes from `dfe_vfs::properties`, which asks the OS
//! for one file. The sheet opens immediately with a loading state and fills in
//! when the background gather finishes; hashes start when their tab is first
//! opened because they read the whole file.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use dfe_core::EntryInfo;
use dfe_vfs::VfsProvider;
use gpui::{
    AppContext, ClickEvent, Context, Div, FontWeight, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, Task, div, prelude::*, px, rgb, rgba,
};

use crate::app::ExplorerApp;
use crate::icons;
use crate::state::format_bytes;
use crate::{theme, ui};

/// One tab of the sheet, in Windows' order.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PropertyTab {
    General,
    Shortcut,
    Compatibility,
    Security,
    Details,
    Signatures,
    Sharing,
    Customize,
    Hashes,
}

impl PropertyTab {
    const ALL: [PropertyTab; 9] = [
        PropertyTab::General,
        PropertyTab::Shortcut,
        PropertyTab::Compatibility,
        PropertyTab::Security,
        PropertyTab::Details,
        PropertyTab::Signatures,
        PropertyTab::Sharing,
        PropertyTab::Customize,
        PropertyTab::Hashes,
    ];

    fn label(self) -> &'static str {
        match self {
            PropertyTab::General => "General",
            PropertyTab::Shortcut => "Shortcut",
            PropertyTab::Compatibility => "Compatibility",
            PropertyTab::Security => "Security",
            PropertyTab::Details => "Details",
            PropertyTab::Signatures => "Signatures",
            PropertyTab::Sharing => "Sharing",
            PropertyTab::Customize => "Customize",
            PropertyTab::Hashes => "Hashes",
        }
    }

    fn icon(self) -> &'static [u8] {
        match self {
            PropertyTab::General => icons::INFO,
            PropertyTab::Shortcut => icons::EXTERNAL_LINK,
            PropertyTab::Compatibility => icons::APP_WINDOW,
            PropertyTab::Security => icons::SHIELD_ALERT,
            PropertyTab::Details => icons::FILE_TEXT,
            PropertyTab::Signatures => icons::CHECK,
            PropertyTab::Sharing => icons::MONITOR,
            PropertyTab::Customize => icons::FOLDER,
            PropertyTab::Hashes => icons::PACKAGE,
        }
    }
}

/// The open Properties sheet for one target.
pub struct PropertiesState {
    pub target: EntryInfo,
    pub tab: PropertyTab,
    pub data: Option<dfe_vfs::properties::PropertiesData>,
    pub loading: bool,
    pub hashes: Option<dfe_vfs::properties::Hashes>,
    pub hashing: bool,
    pub hash_read: Arc<AtomicU64>,
    pub hash_total: u64,
    pub hash_cancel: Arc<AtomicBool>,
    /// Authenticode result, fetched only when its tab is opened.
    pub signatures: Option<Vec<dfe_vfs::properties::Signature>>,
    pub signatures_loading: bool,
    pub error: Option<String>,
    task: Option<Task<()>>,
    hash_task: Option<Task<()>>,
    hash_ticker: Option<Task<()>>,
    signature_task: Option<Task<()>>,
}

impl PropertiesState {
    fn new(target: EntryInfo) -> Self {
        PropertiesState {
            hash_total: target.size,
            target,
            tab: PropertyTab::General,
            data: None,
            loading: true,
            hashes: None,
            hashing: false,
            hash_read: Arc::new(AtomicU64::new(0)),
            hash_cancel: Arc::new(AtomicBool::new(false)),
            signatures: None,
            signatures_loading: false,
            error: None,
            task: None,
            hash_task: None,
            hash_ticker: None,
            signature_task: None,
        }
    }
}

impl ExplorerApp {
    pub(crate) fn close_properties(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.properties.as_ref() {
            state.hash_cancel.store(true, Ordering::Relaxed);
        }
        self.properties = None;
        cx.notify();
    }

    pub(crate) fn open_properties(&mut self, target: EntryInfo, cx: &mut Context<Self>) {
        let mut state = PropertiesState::new(target);
        let path = state.target.path.clone();
        state.task = Some(cx.spawn(async move |this, cx| {
            let data = cx
                .background_spawn(async move { dfe_vfs::properties::gather(Path::new(&path)) })
                .await;
            this.update(cx, |this, cx| {
                if let Some(state) = this.properties.as_mut() {
                    state.data = Some(data);
                    state.loading = false;
                    state.task = None;
                }
                cx.notify();
            })
            .ok();
        }));
        self.properties = Some(state);
        cx.notify();
    }

    /// Properties for the selection, or for the open folder when nothing is
    /// selected (the way Explorer's background menu works).
    pub(crate) fn open_selected_properties(&mut self, cx: &mut Context<Self>) {
        let target = self.selected_entry().cloned().unwrap_or_else(|| {
            let path = self.current_path();
            dfe_vfs::LocalVfs
                .metadata(&path)
                .unwrap_or_else(|_| EntryInfo {
                    name: crate::state::title_for(&path),
                    path,
                    kind: dfe_core::EntryKind::Directory,
                    size: 0,
                    modified_ms: None,
                    created_ms: None,
                    accessed_ms: None,
                    extension: None,
                    hidden: false,
                    readonly: false,
                    symlink: false,
                })
        });
        self.open_properties(target, cx);
    }

    fn select_property_tab(&mut self, tab: PropertyTab, cx: &mut Context<Self>) {
        let (start_hashes, start_signatures) = {
            let Some(state) = self.properties.as_mut() else {
                return;
            };
            state.tab = tab;
            (
                tab == PropertyTab::Hashes && state.hashes.is_none() && !state.hashing,
                tab == PropertyTab::Signatures
                    && state.signatures.is_none()
                    && !state.signatures_loading,
            )
        };
        if start_hashes {
            self.start_hashes(cx);
        }
        if start_signatures {
            self.start_signatures(cx);
        }
        cx.notify();
    }

    fn start_signatures(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.properties.as_mut() else {
            return;
        };
        if state.signatures_loading || state.target.kind == dfe_core::EntryKind::Directory {
            return;
        }
        state.signatures_loading = true;
        let path = state.target.path.clone();
        state.signature_task = Some(cx.spawn(async move |this, cx| {
            let signatures = cx
                .background_spawn(async move { dfe_vfs::properties::signatures(Path::new(&path)) })
                .await;
            this.update(cx, |this, cx| {
                if let Some(state) = this.properties.as_mut() {
                    state.signatures_loading = false;
                    state.signature_task = None;
                    state.signatures = Some(signatures);
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn start_hashes(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.properties.as_mut() else {
            return;
        };
        if state.hashing || state.target.kind == dfe_core::EntryKind::Directory {
            return;
        }
        state.hashing = true;
        state.hashes = None;
        state.error = None;
        state.hash_read.store(0, Ordering::Relaxed);
        state.hash_cancel.store(false, Ordering::Relaxed);
        state.hash_total = state.target.size;
        let path = state.target.path.clone();
        let cancel = state.hash_cancel.clone();
        let progress = state.hash_read.clone();
        state.hash_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    dfe_vfs::properties::hash_file(Path::new(&path), &cancel, &progress)
                })
                .await;
            this.update(cx, |this, cx| {
                if let Some(state) = this.properties.as_mut() {
                    state.hashing = false;
                    state.hash_task = None;
                    match result {
                        Ok(hashes) => state.hashes = Some(hashes),
                        Err(error) => state.error = Some(error),
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        // Repaint the progress bar while the hasher works.
        state.hash_ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let mut done = false;
                if this
                    .update(cx, |this, cx| {
                        let still = this.properties.as_ref().is_some_and(|state| state.hashing);
                        if !still {
                            if let Some(state) = this.properties.as_mut() {
                                state.hash_ticker = None;
                            }
                        }
                        done = !still;
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
                if done {
                    break;
                }
            }
        }));
    }

    /// Re-gather the sheet after a setting changed on disk or in the registry.
    pub(crate) fn reload_properties(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.properties.as_mut() else {
            return;
        };
        if state.task.is_some() {
            return;
        }
        state.loading = true;
        let path = state.target.path.clone();
        state.task = Some(cx.spawn(async move |this, cx| {
            let data = cx
                .background_spawn(async move { dfe_vfs::properties::gather(Path::new(&path)) })
                .await;
            this.update(cx, |this, cx| {
                if let Some(state) = this.properties.as_mut() {
                    state.data = Some(data);
                    state.loading = false;
                    state.task = None;
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn copy_property_value(&mut self, value: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(value.clone()));
        self.notice = Some("Copied to the clipboard".to_string());
        cx.notify();
    }

    // ------------------------------------------------------------------ render

    pub(crate) fn properties_modal(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(state) = self.properties.as_ref() else {
            return div().id("properties-empty");
        };
        let target = state.target.clone();
        let tab = state.tab;
        let is_dir = target.kind == dfe_core::EntryKind::Directory;
        let has_shortcut = target
            .extension
            .as_deref()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"));
        let tabs: Vec<PropertyTab> = PropertyTab::ALL
            .into_iter()
            .filter(|tab| match tab {
                PropertyTab::Shortcut => has_shortcut,
                PropertyTab::Customize => is_dir,
                PropertyTab::Hashes => !is_dir,
                _ => true,
            })
            .collect();
        let mut tab_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_5()
            .pt_4();
        for candidate in tabs {
            let active = candidate == tab;
            tab_row = tab_row.child(
                div()
                    .id(format!("property-tab-{}", candidate.label()))
                    .h(px(28.))
                    .px_2()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .text_size(px(theme::FONT_META))
                    .text_color(if active {
                        rgb(theme::accent_soft())
                    } else {
                        rgb(theme::muted())
                    })
                    .when(active, |pill| pill.bg(rgba(theme::accent_wash())))
                    .when(!active, |pill| {
                        pill.hover(|style| style.bg(rgba(theme::hover())))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.select_property_tab(candidate, cx);
                    }))
                    .child(icons::icon(
                        candidate.icon(),
                        12.,
                        if active {
                            theme::accent()
                        } else {
                            theme::muted()
                        },
                    ))
                    .child(candidate.label()),
            );
        }
        let content = self.properties_content(tab, cx);
        div()
            .id("properties-scrim")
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
                this.close_properties(cx);
            }))
            .child(
                div()
                    .id("properties-panel")
                    .w(px(660.))
                    .h(px(560.))
                    .rounded(px(theme::RADIUS_XL))
                    .border_1()
                    .border_color(rgba(theme::border_strong()))
                    .bg(rgb(theme::popover()))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_5()
                            .pt_4()
                            .child(
                                div()
                                    .size(px(34.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgba(theme::accent_wash()))
                                    .child(icons::icon(
                                        ui::entry_icon(&target),
                                        18.,
                                        ui::entry_color(&target),
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(px(theme::FONT_TITLE))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::text()))
                                            .truncate()
                                            .child(target.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(theme::FONT_TINY))
                                            .text_color(rgb(theme::faint()))
                                            .truncate()
                                            .child(target.path.clone()),
                                    ),
                            )
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id("properties-close")
                                    .size(px(24.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgba(theme::hover_strong())))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.close_properties(cx);
                                    }))
                                    .child(icons::icon(icons::X, 12., theme::muted())),
                            ),
                    )
                    .child(tab_row)
                    .child(
                        div()
                            .mx_5()
                            .mt_3()
                            .h(px(1.))
                            .flex_none()
                            .bg(rgba(theme::border_soft())),
                    )
                    .child(
                        div()
                            .id("properties-content")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .scrollbar_width(px(8.))
                            .p_5()
                            .flex()
                            .flex_col()
                            .child(content),
                    )
                    .child(
                        div()
                            .h(px(52.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .px_5()
                            .border_t_1()
                            .border_color(rgba(theme::border_soft()))
                            .child(
                                ui::pill_button("properties-done", "Done", icons::CHECK).on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.close_properties(cx);
                                    }),
                                ),
                            ),
                    ),
            )
    }

    fn properties_content(&mut self, tab: PropertyTab, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(state) = self.properties.as_ref() else {
            return div().into_any_element();
        };
        if state.loading && state.data.is_none() {
            return div()
                .py_8()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::muted()))
                .child("Reading properties…")
                .into_any_element();
        }
        let Some(data) = state.data.clone() else {
            return div().into_any_element();
        };
        match tab {
            PropertyTab::General => self.general_tab(&data, cx).into_any_element(),
            PropertyTab::Shortcut => shortcut_tab(&data).into_any_element(),
            PropertyTab::Compatibility => self.compatibility_tab(&data, cx).into_any_element(),
            PropertyTab::Security => security_tab(&data).into_any_element(),
            PropertyTab::Details => details_tab(&data).into_any_element(),
            PropertyTab::Signatures => self.signatures_tab().into_any_element(),
            PropertyTab::Sharing => self.sharing_tab(&data, cx).into_any_element(),
            PropertyTab::Customize => self.customize_tab(&data, cx).into_any_element(),
            PropertyTab::Hashes => self.hashes_tab(cx).into_any_element(),
        }
    }

    fn compatibility_tab(
        &mut self,
        data: &dfe_vfs::properties::PropertiesData,
        cx: &mut Context<Self>,
    ) -> Div {
        let raw = data.compatibility.raw.clone();
        let tokens: Vec<String> = raw
            .split_whitespace()
            .filter(|token| *token != "~")
            .map(|token| token.to_uppercase())
            .collect();
        let has = |token: &str| tokens.iter().any(|item| item == token);
        let mode = if has("WIN7RTM") {
            "Windows 7"
        } else if has("WIN8RTM") {
            "Windows 8"
        } else if has("WIN81RTM") {
            "Windows 8.1"
        } else if has("WIN10RTM") {
            "Windows 10"
        } else {
            "None"
        };
        let path = data.path.clone();
        let mut page = div().flex().flex_col().gap_3();
        page = page.child(ui::section_label("COMPATIBILITY MODE"));
        let mut modes = div().flex().flex_wrap().gap_1();
        for candidate in [
            "None",
            "Windows 7",
            "Windows 8",
            "Windows 8.1",
            "Windows 10",
        ] {
            let token = match candidate {
                "Windows 7" => Some("WIN7RTM"),
                "Windows 8" => Some("WIN8RTM"),
                "Windows 8.1" => Some("WIN81RTM"),
                "Windows 10" => Some("WIN10RTM"),
                _ => None,
            };
            let active = mode == candidate;
            let path = path.clone();
            let tokens = tokens.clone();
            modes = modes.child(
                ui::pill_button("compat-mode", candidate, icons::APP_WINDOW)
                    .when(active, |pill| pill.bg(rgba(theme::accent_wash())))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let mut next: Vec<String> = tokens
                            .iter()
                            .filter(|item| {
                                !matches!(
                                    item.as_str(),
                                    "WIN7RTM" | "WIN8RTM" | "WIN81RTM" | "WIN10RTM"
                                )
                            })
                            .cloned()
                            .collect();
                        if let Some(token) = token {
                            next.push(token.to_string());
                        }
                        this.apply_compatibility(&path, next, cx);
                    })),
            );
        }
        page = page.child(modes);
        page = page.child(ui::section_label("SETTINGS"));
        for (token, label) in [
            ("RUNASADMIN", "Run this program as an administrator"),
            ("HIGHDPIAWARE", "Override high DPI scaling behaviour"),
            (
                "DISABLEDXMAXIMIZEDWINDOWEDMODE",
                "Disable fullscreen optimizations",
            ),
        ] {
            let active = has(token);
            let path = path.clone();
            let tokens = tokens.clone();
            page = page.child(
                div()
                    .id(format!("compat-toggle-{label}"))
                    .h(px(34.))
                    .px_2()
                    .rounded(px(theme::RADIUS_SM))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgba(theme::hover())))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let mut next = tokens.clone();
                        if let Some(index) = next.iter().position(|item| item == token) {
                            next.remove(index);
                        } else {
                            next.push(token.to_string());
                        }
                        this.apply_compatibility(&path, next, cx);
                    }))
                    .child(
                        div()
                            .size(px(16.))
                            .rounded(px(theme::RADIUS_XS))
                            .border_1()
                            .border_color(rgba(if active {
                                theme::accent()
                            } else {
                                theme::border_strong()
                            }))
                            .when(active, |box_| box_.bg(rgb(theme::accent())))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(active, |box_| {
                                box_.child(icons::icon(icons::CHECK, 10., theme::on_accent()))
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(theme::FONT_UI))
                            .text_color(rgb(theme::text_soft()))
                            .child(label),
                    ),
            );
        }
        page.child(
            div()
                .text_size(px(theme::FONT_META))
                .text_color(rgb(theme::faint()))
                .child("Saved for your Windows account in the compatibility flags Explorer uses."),
        )
    }

    fn apply_compatibility(&mut self, path: &str, tokens: Vec<String>, cx: &mut Context<Self>) {
        let value = if tokens.is_empty() {
            None
        } else {
            Some(format!("~ {}", tokens.join(" ")))
        };
        let path = path.to_string();
        cx.spawn(async move |this, cx| {
            cx.background_spawn(async move {
                dfe_vfs::properties::set_compatibility(Path::new(&path), value.as_deref())
            })
            .await
            .ok();
            this.update(cx, |this, cx| this.reload_properties(cx)).ok();
        })
        .detach();
    }

    fn sharing_tab(
        &mut self,
        data: &dfe_vfs::properties::PropertiesData,
        cx: &mut Context<Self>,
    ) -> Div {
        let path = data.path.clone();
        let shares = data.sharing.clone();
        let mut page = div().flex().flex_col().gap_3();
        if shares.is_empty() {
            page = page.child(ui::section_label("NETWORK SHARING")).child(
                div()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::muted()))
                    .child("This item is not shared over the network."),
            );
        } else {
            page = page.child(ui::section_label("SHARED AS"));
        }
        for share in &shares {
            let name_stop = share.name.clone();
            let name_read = share.name.clone();
            let name_write = share.name.clone();
            let mut card = div()
                .rounded(px(theme::RADIUS_SM))
                .border_1()
                .border_color(rgba(theme::border()))
                .p_3()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(theme::FONT_UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::text()))
                                .child(format!("\\\\{}\\{}", "this computer", share.name)),
                        )
                        .child(ui::badge(format!("{} open", share.current_uses))),
                )
                .child(ui::meta_row_mono("Path", share.path.clone()))
                .when(!share.remark.is_empty(), |card| {
                    card.child(ui::meta_row("Comment", share.remark.clone()))
                });
            for permission in &share.permissions {
                card = card.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(theme::FONT_META))
                                .text_color(rgb(theme::text_soft()))
                                .child(permission.identity.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(theme::FONT_META))
                                .text_color(rgb(theme::muted()))
                                .child(permission.access.clone()),
                        ),
                );
            }
            page = page.child(
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            ui::pill_button(
                                format!("share-read-{}", share.name),
                                "Read only",
                                icons::EYE,
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.set_share_access(name_read.clone(), false, cx);
                                },
                            )),
                        )
                        .child(
                            ui::pill_button(
                                format!("share-write-{}", share.name),
                                "Read & write",
                                icons::PENCIL,
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.set_share_access(name_write.clone(), true, cx);
                                },
                            )),
                        )
                        .child(div().flex_1())
                        .child(
                            ui::pill_button(
                                format!("stop-sharing-{name_stop}"),
                                "Stop sharing",
                                icons::X,
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.stop_sharing(name_stop.clone(), cx);
                                },
                            )),
                        ),
                ),
            );
        }
        if shares.is_empty() && data.is_dir {
            let share_path = path.clone();
            page = page.child(
                ui::pill_button("share-folder", "Share this folder", icons::MONITOR).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.share_folder(share_path.clone(), cx);
                    }),
                ),
            );
        }
        page
    }

    /// Share the folder under its own name, readable on the network.
    fn share_folder(&mut self, path: String, cx: &mut Context<Self>) {
        let name = default_share_name(&path);
        self.run_share_helper(vec!["add".to_string(), path, name], cx);
    }

    /// Remove one share by name.
    fn stop_sharing(&mut self, share: String, cx: &mut Context<Self>) {
        self.run_share_helper(vec!["remove".to_string(), share], cx);
    }

    /// Change one share's permission level.
    fn set_share_access(&mut self, share: String, writable: bool, cx: &mut Context<Self>) {
        self.run_share_helper(
            vec![
                "access".to_string(),
                share,
                if writable { "write" } else { "read" }.to_string(),
            ],
            cx,
        );
    }

    /// Run the elevated share helper, then re-read the shares. The UAC prompt
    /// is the only thing the user sees from the helper process.
    fn run_share_helper(&mut self, helper_args: Vec<String>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let launched = cx
                .background_spawn(async move {
                    let Ok(exe) = std::env::current_exe() else {
                        return false;
                    };
                    let mut args = vec!["--share-helper".to_string()];
                    args.extend(helper_args);
                    dfe_vfs::run_elevated(&exe.to_string_lossy(), &args)
                })
                .await;
            this.update(cx, |this, cx| {
                if !launched {
                    this.notice = Some("Sharing was not changed".to_string());
                }
                this.reload_properties(cx);
            })
            .ok();
        })
        .detach();
    }

    fn customize_tab(
        &mut self,
        data: &dfe_vfs::properties::PropertiesData,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(customize) = data.customize.clone() else {
            return div();
        };
        let path = data.path.clone();
        let mut page = div().flex().flex_col().gap_3();
        page = page
            .child(ui::section_label("OPTIMIZE THIS FOLDER FOR"))
            .child(
                div()
                    .text_size(px(theme::FONT_UI))
                    .text_color(rgb(theme::muted()))
                    .child(if customize.folder_type.is_empty() {
                        "Not customized".to_string()
                    } else {
                        customize.folder_type.clone()
                    }),
            );
        let mut choices = div().flex().flex_wrap().gap_1();
        for folder_type in ["General items", "Documents", "Pictures", "Music", "Videos"] {
            let path = path.clone();
            let active = customize.folder_type == folder_type;
            choices = choices.child(
                ui::pill_button(
                    format!("folder-type-{folder_type}"),
                    folder_type,
                    icons::FOLDER,
                )
                .when(active, |pill| pill.bg(rgba(theme::accent_wash())))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let path = path.clone();
                    let folder_type = folder_type.to_string();
                    this.run_property_action(cx, move || {
                        dfe_vfs::properties::set_folder_type(Path::new(&path), &folder_type)
                    });
                })),
            );
        }
        page = page
            .child(choices)
            .child(ui::section_label("CUSTOM DETAILS"));
        if !customize.icon.is_empty() {
            page = page.child(ui::meta_row("Icon", customize.icon.clone()));
        }
        if !customize.localized_name.is_empty() {
            page = page.child(ui::meta_row(
                "Localized name",
                customize.localized_name.clone(),
            ));
        }
        if !customize.info_tip.is_empty() {
            page = page.child(ui::meta_row("Info tip", customize.info_tip.clone()));
        }
        page = page.child(
            div()
                .text_size(px(theme::FONT_META))
                .text_color(rgb(theme::faint()))
                .child(if customize.has_desktop_ini {
                    "Stored in this folder's desktop.ini"
                } else {
                    "No desktop.ini in this folder"
                }),
        );
        if customize.has_desktop_ini {
            let path = path.clone();
            page = page.child(
                ui::pill_button("customize-clear", "Remove customization", icons::TRASH_2)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let path = path.clone();
                        this.run_property_action(cx, move || {
                            dfe_vfs::properties::clear_folder_customization(Path::new(&path))
                        });
                    })),
            );
        }
        page
    }

    fn run_property_action(
        &mut self,
        cx: &mut Context<Self>,
        action: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) {
        self.reload_properties(cx);
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { action() }).await;
            this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.notice = Some(error);
                }
                this.reload_properties(cx);
            })
            .ok();
        })
        .detach();
    }

    fn general_tab(
        &mut self,
        data: &dfe_vfs::properties::PropertiesData,
        cx: &mut Context<Self>,
    ) -> Div {
        let general = &data.general;
        let path = data.path.clone();
        let folder_size = self.folder_sizes.get(&path).copied();
        let busy = self.folder_size_calculating.as_deref() == Some(path.as_str());
        let mut page = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(ui::section_label("GENERAL"))
            .child(row("Type", general.type_label.clone()))
            .child(row("Location", general.location.clone()));
        if data.is_dir {
            page = page.child(match folder_size {
                Some(size) => row("Size", format_bytes(size)),
                None => div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .py_1p5()
                    .border_b_1()
                    .border_color(rgba(theme::border_soft()))
                    .child(
                        div()
                            .text_size(px(theme::FONT_LABEL))
                            .text_color(rgb(theme::faint()))
                            .child("Size"),
                    )
                    .child(
                        div()
                            .id("properties-folder-size")
                            .h(px(24.))
                            .px_2()
                            .rounded(px(theme::RADIUS_SM))
                            .border_1()
                            .border_color(rgba(theme::border()))
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .text_size(px(theme::FONT_META))
                            .text_color(rgb(theme::accent_soft()))
                            .hover(|style| style.bg(rgba(theme::hover())))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.calculate_folder_size(path.clone(), cx);
                            }))
                            .child(icons::icon(icons::ROTATE_CW, 12., theme::accent_soft()))
                            .child(if busy { "Calculating…" } else { "Calculate" }),
                    ),
            });
        } else {
            page = page
                .child(row("Size", format_bytes(general.size)))
                .child(row("Size on disk", format_bytes(general.size_on_disk)));
        }
        page = page
            .child(row(
                "Created",
                crate::state::format_date(general.created_ms),
            ))
            .child(row(
                "Modified",
                crate::state::format_date(general.modified_ms),
            ))
            .child(row(
                "Accessed",
                crate::state::format_date(general.accessed_ms),
            ));
        if !general.attributes.is_empty() {
            page = page.child(row("Attributes", general.attributes.join(", ")));
        }
        if !general.owner.is_empty() {
            page = page.child(row("Owner", general.owner.clone()));
        }
        page
    }

    fn hashes_tab(&mut self, cx: &mut Context<Self>) -> Div {
        let Some(state) = self.properties.as_ref() else {
            return div();
        };
        let hashing = state.hashing;
        let hashes = state.hashes.clone();
        let read = state.hash_read.load(Ordering::Relaxed);
        let total = state.hash_total;
        let mut page = div().flex().flex_col().gap_2();
        page = page.child(ui::section_label("FILE HASHES"));
        match hashes {
            Some(hashes) => {
                for (label, value) in [
                    ("MD5", hashes.md5),
                    ("SHA-1", hashes.sha1),
                    ("SHA-256", hashes.sha256),
                    ("SHA-512", hashes.sha512),
                ] {
                    let copy = value.clone();
                    page = page.child(
                        div()
                            .rounded(px(theme::RADIUS_SM))
                            .border_1()
                            .border_color(rgba(theme::border()))
                            .p_2()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(px(theme::FONT_TINY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::faint()))
                                    .child(label),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::FONT_META))
                                            .text_color(rgb(theme::text_soft()))
                                            .child(value),
                                    )
                                    .child(
                                        div()
                                            .id(format!("hash-copy-{label}"))
                                            .size(px(22.))
                                            .rounded(px(theme::RADIUS_XS))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|style| style.bg(rgba(theme::hover_strong())))
                                            .on_click(cx.listener(
                                                move |this, _: &ClickEvent, _, cx| {
                                                    this.copy_property_value(copy.clone(), cx);
                                                },
                                            ))
                                            .child(icons::icon(icons::COPY, 12., theme::muted())),
                                    ),
                            ),
                    );
                }
            }
            None => {
                if hashing {
                    let fraction = if total == 0 {
                        0.0
                    } else {
                        (read as f32 / total as f32).clamp(0., 1.)
                    };
                    page = page
                        .child(
                            div()
                                .text_size(px(theme::FONT_META))
                                .text_color(rgb(theme::muted()))
                                .child(format!(
                                    "Hashing… {} of {}",
                                    format_bytes(read),
                                    format_bytes(total)
                                )),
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
                                        .w(px(600. * fraction)),
                                ),
                        );
                } else {
                    page = page.child(
                        ui::pill_button("hash-start", "Compute hashes", icons::PACKAGE).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.start_hashes(cx);
                            }),
                        ),
                    );
                }
            }
        }
        page
    }

    fn signatures_tab(&mut self) -> Div {
        let Some(state) = self.properties.as_ref() else {
            return div();
        };
        let loading = state.signatures_loading;
        let signatures = state.signatures.clone();
        let mut page = div().flex().flex_col().gap_2();
        page = page.child(ui::section_label("DIGITAL SIGNATURES"));
        if loading {
            return page.child(
                div()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::muted()))
                    .child("Checking the digital signature…"),
            );
        }
        let Some(signatures) = signatures else {
            return page.child(
                div()
                    .text_size(px(theme::FONT_META))
                    .text_color(rgb(theme::muted()))
                    .child("Signature information is not available."),
            );
        };
        for signature in &signatures {
            let valid = signature.status.eq_ignore_ascii_case("valid");
            page = page.child(
                div()
                    .rounded(px(theme::RADIUS_SM))
                    .border_1()
                    .border_color(rgba(theme::border()))
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icons::icon(
                                if valid {
                                    icons::CHECK
                                } else {
                                    icons::SHIELD_ALERT
                                },
                                14.,
                                if valid {
                                    theme::emerald()
                                } else {
                                    theme::amber()
                                },
                            ))
                            .child(
                                div()
                                    .text_size(px(theme::FONT_UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(if valid {
                                        theme::emerald()
                                    } else {
                                        theme::amber()
                                    }))
                                    .child(if signature.status.is_empty() {
                                        "Unknown".to_string()
                                    } else {
                                        signature.status.clone()
                                    }),
                            ),
                    )
                    .when(!signature.message.is_empty(), |card| {
                        card.child(row("Message", signature.message.clone()))
                    })
                    .when(!signature.signer.is_empty(), |card| {
                        card.child(row("Signer", signature.signer.clone()))
                    })
                    .when(!signature.issuer.is_empty(), |card| {
                        card.child(row("Issuer", signature.issuer.clone()))
                    })
                    .when(!signature.expires.is_empty(), |card| {
                        card.child(row("Expires", signature.expires.clone()))
                    })
                    .when(!signature.timestamp.is_empty(), |card| {
                        card.child(row("Timestamp", signature.timestamp.clone()))
                    }),
            );
        }
        page
    }
}

// ---------------------------------------------------------------------- tabs

fn row(label: &'static str, value: impl Into<gpui::SharedString>) -> Div {
    ui::meta_row(label, value)
}

/// A share name from the folder name, without characters Windows rejects.
fn default_share_name(path: &str) -> String {
    let name = Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Shared".to_string());
    let cleaned: String = name
        .chars()
        .map(|character| match character {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            other => other,
        })
        .collect();
    cleaned.chars().take(60).collect()
}

fn shortcut_tab(data: &dfe_vfs::properties::PropertiesData) -> Div {
    let Some(shortcut) = data.shortcut.clone() else {
        return div()
            .text_size(px(theme::FONT_UI))
            .text_color(rgb(theme::muted()))
            .child("This item is not a shortcut.");
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(ui::section_label("SHORTCUT"))
        .child(row("Target", shortcut.target))
        .child(row("Target type", shortcut.target_type))
        .child(row("Start in", shortcut.start_in))
        .child(row("Arguments", shortcut.arguments))
        .child(row("Run", shortcut.run))
        .child(row("Comment", shortcut.comment))
        .child(row("Icon", shortcut.icon))
}

fn security_tab(data: &dfe_vfs::properties::PropertiesData) -> Div {
    let security = &data.security;
    let mut page = div().flex().flex_col().gap_1();
    page = page
        .child(ui::section_label("OWNER"))
        .child(
            div()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::text_soft()))
                .child(if security.owner.is_empty() {
                    "Unknown".to_string()
                } else {
                    security.owner.clone()
                }),
        )
        .child(ui::section_label("GROUP"))
        .child(
            div()
                .text_size(px(theme::FONT_UI))
                .text_color(rgb(theme::text_soft()))
                .child(security.group.clone()),
        )
        .child(ui::section_label("PERMISSIONS"));
    if security.entries.is_empty() {
        page = page.child(
            div()
                .text_size(px(theme::FONT_META))
                .text_color(rgb(theme::muted()))
                .child("No permission entries could be read."),
        );
    }
    for entry in &security.entries {
        page = page.child(
            div()
                .rounded(px(theme::RADIUS_SM))
                .border_1()
                .border_color(rgba(theme::border()))
                .px_2()
                .py_1()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(10.))
                        .h(px(10.))
                        .rounded_full()
                        .flex_none()
                        .bg(rgb(if entry.allow {
                            theme::emerald()
                        } else {
                            theme::rose()
                        })),
                )
                .child(
                    div()
                        .w(px(220.))
                        .flex_none()
                        .truncate()
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::text_soft()))
                        .child(entry.identity.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::muted()))
                        .child(entry.access.clone()),
                )
                .when(entry.inherited, |line| line.child(ui::badge("inherited"))),
        );
    }
    page
}

fn details_tab(data: &dfe_vfs::properties::PropertiesData) -> Div {
    let mut page = div().flex().flex_col().gap_1();
    page = page.child(ui::section_label("DETAILS"));
    if data.details.is_empty() {
        page = page.child(
            div()
                .text_size(px(theme::FONT_META))
                .text_color(rgb(theme::muted()))
                .child("No extended details for this item."),
        );
    }
    for (label, value) in &data.details {
        page = page.child(
            div()
                .flex()
                .items_start()
                .gap_3()
                .py_0p5()
                .child(
                    div()
                        .w(px(150.))
                        .flex_none()
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::faint()))
                        .child(label.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(theme::FONT_META))
                        .text_color(rgb(theme::text_soft()))
                        .child(value.clone()),
                ),
        );
    }
    page
}
