use crate::model::{
    models_for, DrawerTab, LatentState, OpenMenu, MEETING_QUICK_ACTIONS,
};
use rune::tok::{motion, type_};
use rune::{
    col, el, row, text, Align, Color, Cx, El, ScrollSpec, TextStyle, Tx,
};
use rune_kit::{
    root, Badge, BadgeVariant, Button, ButtonVariant, Callout, CalloutVariant, Checkbox,
    ControlSize, Divider, Kit, Markdown, MarkdownStyle, PaletteSeed, Select, Slider, TextArea,
    TextInput,
};

fn hex(rgb: u32) -> Color {
    Color::srgb(rgb)
}

fn hexa(rgb: u32, a: u8) -> Color {
    Color::srgba_u8(
        ((rgb >> 16) & 0xff) as u8,
        ((rgb >> 8) & 0xff) as u8,
        (rgb & 0xff) as u8,
        a,
    )
}

fn latent_kit() -> Kit {
    let mut k = Kit::from_palette(PaletteSeed {
        bg: hex(0x0b0d14),
        fg: hex(0xf1f5f9),
        accent: hex(0x8b5cf6),
    });
    k.c.bg_base = hex(0x0b0d14);
    k.c.surface_base = hex(0x111420);
    k.c.surface_raised = hex(0x171b2a);
    k.c.surface_float = hex(0x151927);
    k.c.border_weak = hexa(0xffffff, 18);
    k.c.border_base = hexa(0xffffff, 28);
    k.c.border_strong = hexa(0xffffff, 42);
    k.c.text_base = hex(0xf1f5f9);
    k.c.text_muted = hex(0x94a3b8);
    k.c.text_faint = hex(0x64748b);
    k
}

fn label_style(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight)
}

pub fn view(s: &LatentState, _cx: &mut Cx<LatentState>) -> El {
    let k = latent_kit();
    let mut layer = Vec::new();

    let mut shell = row().key("shell").w_full().h_full().fill(k.c.bg_base);
    if s.sidebar_open {
        shell = shell.child(sidebar(s, &k));
    }

    let mut split = row()
        .key("workspace-split")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .w_full()
        .child(chat_column(s, &k));
    if s.drawer_open {
        split = split.child(meeting_panel(s, &k, &mut layer));
    }

    let main_area = col()
        .key("main-area")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .h_full()
        .child(header(s, &k, &mut layer))
        .child(split);

    let body = shell.child(main_area);

    if s.settings_open {
        let modal = settings_modal(s, &k, &mut layer);
        layer.push(modal);
    }

    root(body, layer)
}

fn sidebar(s: &LatentState, k: &Kit) -> El {
    let brand = row()
        .key("brand")
        .w_full()
        .items_center()
        .justify_between()
        .px(4.0)
        .pb(10.0)
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(
                    el().key("logo-dot")
                        .size(22.0, 22.0)
                        .radius(6.0)
                        .gradient(hex(0x8b5cf6), hex(0x06b6d4)),
                )
                .child(
                    text("Latent")
                        .font(label_style(16.0, 600.0))
                        .color(k.c.text_base),
                ),
        )
        .child(
            Button::new("‹")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .help("Collapse sidebar")
                .on_press(|s: &mut LatentState| s.sidebar_open = false)
                .build(k)
                .key("sidebar-collapse")
                .label("Collapse sidebar"),
        );

    let new_btn = Button::new("+ New Meeting")
        .variant(ButtonVariant::Neutral)
        .on_press(|s: &mut LatentState| s.new_meeting())
        .build(k)
        .key("new-meeting-btn")
        .w_full();

    let mut list = col().key("session-items").w_full().gap(4.0).py(6.0);
    for (idx, sess) in s.sessions.iter().enumerate() {
        let active = idx == s.active_session_idx;
        let title = sess.title.clone();
        let row_bg = if active {
            hexa(0x8b5cf6, 40)
        } else {
            Color::TRANSPARENT
        };
        let row_border = if active {
            hexa(0x8b5cf6, 95)
        } else {
            Color::TRANSPARENT
        };

        let del = el()
            .key(format!("del-session-{idx}"))
            .role("button")
            .label("Delete meeting")
            .size(20.0, 20.0)
            .radius(5.0)
            .center()
            .hover_fill(hexa(0xef4444, 40))
            .on_press(move |s: &mut LatentState| s.delete_session(idx))
            .child(
                text("×")
                    .font(label_style(13.0, 500.0))
                    .color(k.c.text_faint),
            );

        let item = row()
            .key(format!("session-{idx}"))
            .role("button")
            .label(title.clone())
            .w_full()
            .items_center()
            .justify_between()
            .px(10.0)
            .py(8.0)
            .radius(8.0)
            .fill(row_bg)
            .border(1.0, row_border)
            .hover_fill(hexa(0xffffff, 16))
            .on_press(move |s: &mut LatentState| s.select_session(idx))
            .child(
                text(title)
                    .font(label_style(13.0, if active { 500.0 } else { 400.0 }))
                    .color(if active { k.c.text_base } else { k.c.text_muted })
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(del);

        list = list.child(item);
    }

    let scroll = el()
        .key("session-scroll")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(ScrollSpec { stick_bottom: false })
        .child(list);

    let export_label = if s.export_feedback {
        "Copied Markdown!"
    } else {
        "Export Notes"
    };

    let footer = col()
        .key("sidebar-footer")
        .w_full()
        .gap(6.0)
        .pt(8.0)
        .child(Divider::horizontal().build(k))
        .child(
            Button::new(export_label)
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut LatentState, tx: &mut Tx| {
                    let md = s.active_session().to_markdown();
                    tx.copy(md);
                    s.export_feedback = true;
                })
                .build(k)
                .key("export-notes-btn")
                .w_full(),
        )
        .child(
            Button::new("Settings")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut LatentState| s.open_settings())
                .build(k)
                .key("settings-btn")
                .w_full(),
        );

    col()
        .key("sidebar")
        .w(232.0)
        .min_w(232.0)
        .h_full()
        .padding(12.0)
        .gap(8.0)
        .fill(k.c.surface_base)
        .border_sides([0.0, 1.0, 0.0, 0.0], k.c.border_weak)
        .child(brand)
        .child(new_btn)
        .child(scroll)
        .child(footer)
}

fn header(s: &LatentState, k: &Kit, layer: &mut Vec<El>) -> El {
    let provider_label = if s.config.active_provider == "openai" {
        "OpenAI"
    } else {
        "Google Gemini"
    };

    let provider_select = Select::new("header-provider", &["Google Gemini", "OpenAI"])
        .current(Some(provider_label))
        .open(s.open_menu == Some(OpenMenu::Provider))
        .on_toggle(|s: &mut LatentState| {
            s.open_menu = if s.open_menu == Some(OpenMenu::Provider) {
                None
            } else {
                Some(OpenMenu::Provider)
            };
        })
        .on_close(|s: &mut LatentState| {
            if s.open_menu == Some(OpenMenu::Provider) {
                s.open_menu = None;
            }
        })
        .on_choose(|s: &mut LatentState, chosen: &str, _: &mut Tx| {
            let id = if chosen == "OpenAI" { "openai" } else { "google" };
            s.config.active_provider = id.to_string();
            s.open_menu = None;
            s.save_config_quiet();
            if s.config.active_config().api_key.trim().is_empty() {
                s.open_settings();
            }
        })
        .build(k, layer)
        .key("header-provider-select")
        .label("AI provider");

    let active_model_id = s.config.active_config().selected_model;
    let model_defs = models_for(&s.config.active_provider);
    let mut model_labels: Vec<String> = model_defs.iter().map(|(_, name)| (*name).to_string()).collect();
    let current_model_label = model_defs
        .iter()
        .find(|(id, _)| *id == active_model_id)
        .map(|(_, name)| (*name).to_string())
        .unwrap_or_else(|| {
            if !active_model_id.is_empty() {
                model_labels.push(active_model_id.clone());
                active_model_id.clone()
            } else {
                model_defs[0].1.to_string()
            }
        });
    let model_refs: Vec<&str> = model_labels.iter().map(String::as_str).collect();

    let model_select = Select::new("header-model", &model_refs)
        .current(Some(current_model_label.as_str()))
        .open(s.open_menu == Some(OpenMenu::Model))
        .on_toggle(|s: &mut LatentState| {
            s.open_menu = if s.open_menu == Some(OpenMenu::Model) {
                None
            } else {
                Some(OpenMenu::Model)
            };
        })
        .on_close(|s: &mut LatentState| {
            if s.open_menu == Some(OpenMenu::Model) {
                s.open_menu = None;
            }
        })
        .on_choose(|s: &mut LatentState, chosen: &str, _: &mut Tx| {
            let prov = s.config.active_provider.clone();
            let id = models_for(&prov)
                .iter()
                .find(|(_, name)| *name == chosen)
                .map(|(id, _)| (*id).to_string())
                .unwrap_or_else(|| chosen.to_string());
            if let Some(p) = s.config.providers.get_mut(&prov) {
                p.selected_model = id;
            }
            s.open_menu = None;
            s.save_config_quiet();
        })
        .build(k, layer)
        .key("header-model-select")
        .label("AI model");

    let tr_count = s.active_session().transcript.len();
    let meeting_label = if tr_count > 0 {
        format!("Meeting ({tr_count})")
    } else {
        "Meeting".to_string()
    };

    let (status_text, status_variant) = if s.is_streaming() {
        ("Streaming…", BadgeVariant::Accent)
    } else if s.active_channels.len() == 2 {
        ("Mic + Sys", BadgeVariant::Success)
    } else if s.active_channels.iter().any(|c| c == "monitor") {
        ("Sys Live", BadgeVariant::Success)
    } else if s.active_channels.iter().any(|c| c == "mic") {
        ("Mic Live", BadgeVariant::Success)
    } else if s.config.active_config().api_key.trim().is_empty() {
        ("No API key", BadgeVariant::Warning)
    } else {
        ("Ready", BadgeVariant::Neutral)
    };

    let mut hdr = row()
        .key("header")
        .w_full()
        .h(52.0)
        .min_h(52.0)
        .px(14.0)
        .gap(8.0)
        .items_center()
        .fill(k.c.surface_base)
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak);

    if !s.sidebar_open {
        hdr = hdr.child(
            Button::new("›")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .help("Expand sidebar")
                .on_press(|s: &mut LatentState| s.sidebar_open = true)
                .build(k)
                .key("sidebar-expand")
                .label("Expand sidebar"),
        );
    }

    hdr.child(provider_select)
        .child(model_select)
        .child(el().grow(1.0))
        .child(
            Button::new(if s.config.always_on_top { "Pinned" } else { "Pin" })
                .variant(if s.config.always_on_top {
                    ButtonVariant::Contrast
                } else {
                    ButtonVariant::Neutral
                })
                .control_size(ControlSize::Regular)
                .on_press(|s: &mut LatentState| {
                    s.config.always_on_top = !s.config.always_on_top;
                    s.save_config_quiet();
                })
                .build(k)
                .key("pin-btn"),
        )
        .child(
            Button::new(meeting_label)
                .variant(if s.drawer_open {
                    ButtonVariant::Contrast
                } else {
                    ButtonVariant::Neutral
                })
                .control_size(ControlSize::Regular)
                .on_press(|s: &mut LatentState| s.drawer_open = !s.drawer_open)
                .build(k)
                .key("meeting-toggle-btn"),
        )
        .child(
            Badge::new(status_text)
                .variant(status_variant)
                .build(k)
                .key("header-status"),
        )
}

fn chat_column(s: &LatentState, k: &Kit) -> El {
    let sess = s.active_session();
    let content = if sess.messages.is_empty() {
        empty_state(k)
    } else {
        message_list(s, k)
    };

    let mut column = col()
        .key("chat-column")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .h_full()
        .child(content);

    if !sess.messages.is_empty() {
        column = column.child(quick_actions_bar(s, k));
    }

    if let Some(img) = &s.attached_image {
        column = column.child(attachment_bar(img.bytes, &img.tool, k));
    }

    column.child(composer_bar(s, k))
}

fn empty_state(k: &Kit) -> El {
    let mut chips = row()
        .key("empty-chips")
        .w_full()
        .max_w(500.0)
        .gap(8.0)
        .flex_wrap()
        .justify_center();
    for (id, label, prompt) in MEETING_QUICK_ACTIONS {
        let p = *prompt;
        let btn = Button::new(*label)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut LatentState, tx: &mut Tx| s.send_prompt(Some(p), tx))
            .build(k)
            .key(format!("empty-action-{id}"));
        chips = chips.child(btn);
    }

    col()
        .key("empty-state")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .center()
        .px(28.0)
        .gap(14.0)
        .child(
            el().key("empty-logo")
                .size(48.0, 48.0)
                .radius(14.0)
                .gradient(hex(0x8b5cf6), hex(0x06b6d4)),
        )
        .child(
            text("Ready for your meeting")
                .font(type_::TITLE)
                .color(k.c.text_base),
        )
        .child(
            text("Capture mic + system audio live, snap a slide with the camera button, or ask for concise replies.")
                .font(label_style(13.0, 400.0))
                .color(k.c.text_muted)
                .wrap()
                .align(Align::Center)
                .w_full()
                .max_w(460.0),
        )
        .child(chips)
}

fn message_list(s: &LatentState, k: &Kit) -> El {
    let mut stack = col()
        .key("msg-stack")
        .w_full()
        .max_w(760.0)
        .px(18.0)
        .py(14.0)
        .gap(10.0);

    for (idx, m) in s.active_session().messages.iter().enumerate() {
        let bubble = if m.role == "user" {
            let mut inner = col().gap(5.0);
            if m.has_image {
                inner = inner.child(
                    Badge::new("Screenshot attached")
                        .variant(BadgeVariant::Accent)
                        .build(k),
                );
            }
            inner = inner.child(
                text(m.text.clone())
                    .font(label_style(13.5, 400.0))
                    .color(k.c.text_base),
            );
            row()
                .key(format!("msg-row-{idx}"))
                .w_full()
                .justify_end()
                .child(
                    el().key(format!("msg-{idx}"))
                        .max_w(540.0)
                        .px(14.0)
                        .py(10.0)
                        .radius(14.0)
                        .fill(hexa(0x8b5cf6, 44))
                        .border(1.0, hexa(0x8b5cf6, 90))
                        .child(inner),
                )
        } else if m.role == "error" {
            row()
                .key(format!("msg-row-{idx}"))
                .w_full()
                .justify_start()
                .child(
                    Callout::new()
                        .variant(CalloutVariant::Danger)
                        .description(m.text.clone())
                        .build(k)
                        .key(format!("msg-err-{idx}"))
                        .max_w(600.0),
                )
        } else {
            let md_text = if m.text.is_empty() && m.streaming {
                "Thinking…".to_string()
            } else {
                m.text.clone()
            };
            let copy_text = m.text.clone();
            let md = Markdown::new(md_text)
                .style(MarkdownStyle::from_kit(k))
                .streaming(m.streaming)
                .selectable(true)
                .build(k)
                .key(format!("md-{idx}"));

            let mut card = col()
                .key(format!("msg-{idx}"))
                .w_full()
                .max_w(640.0)
                .px(14.0)
                .py(10.0)
                .gap(6.0)
                .radius(14.0)
                .fill(k.c.surface_raised)
                .border(1.0, k.c.border_weak)
                .child(md);

            if !copy_text.is_empty() && !m.streaming {
                card = card.child(
                    row().w_full().justify_end().child(
                        Button::new("Copy")
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Regular)
                            .on_press(move |_: &mut LatentState, tx: &mut Tx| {
                                tx.copy(copy_text.clone());
                            })
                            .build(k)
                            .key(format!("copy-msg-{idx}")),
                    ),
                );
            }

            row()
                .key(format!("msg-row-{idx}"))
                .w_full()
                .justify_start()
                .child(card)
        };
        stack = stack.child(bubble);
    }

    el().key("chat-scroll")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(ScrollSpec { stick_bottom: true })
        .child(row().w_full().justify_center().child(stack))
}

fn quick_actions_bar(s: &LatentState, k: &Kit) -> El {
    let mut bar = row()
        .key("quick-actions")
        .w_full()
        .px(16.0)
        .pt(6.0)
        .gap(6.0)
        .flex_wrap();
    for (id, label, prompt) in MEETING_QUICK_ACTIONS {
        let p = *prompt;
        bar = bar.child(
            Button::new(*label)
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .disabled(s.is_streaming())
                .on_press(move |s: &mut LatentState, tx: &mut Tx| s.send_prompt(Some(p), tx))
                .build(k)
                .key(format!("qa-{id}")),
        );
    }
    bar
}

fn attachment_bar(bytes: usize, tool: &str, k: &Kit) -> El {
    let kb = (bytes / 1024).max(1);
    row()
        .key("attachment-bar")
        .w_full()
        .px(18.0)
        .pt(6.0)
        .child(
            row()
                .items_center()
                .gap(8.0)
                .px(10.0)
                .py(5.0)
                .radius(8.0)
                .fill(hexa(0x8b5cf6, 36))
                .border(1.0, hexa(0x8b5cf6, 95))
                .child(
                    text(format!("Screenshot attached ({tool}, {kb} KB PNG)"))
                        .font(label_style(12.0, 500.0))
                        .color(k.c.text_base),
                )
                .child(
                    Button::new("×")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .help("Remove screenshot")
                        .on_press(|s: &mut LatentState| s.attached_image = None)
                        .build(k)
                        .key("remove-attachment")
                        .label("Remove screenshot"),
                ),
        )
}

fn composer_bar(s: &LatentState, k: &Kit) -> El {
    let cam_btn = Button::new(if s.capturing_screen { "…" } else { "Snap" })
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Regular)
        .help("Capture screen for vision context")
        .disabled(s.capturing_screen || s.is_streaming())
        .on_press(|s: &mut LatentState| s.request_screen_capture())
        .build(k)
        .key("capture-screen-btn")
        .label("Capture screen for vision context");

    let editor = TextArea::new(&s.composer)
        .auto_grow(1, 5)
        .plain()
        .placeholder(if s.attached_image.is_some() {
            "Ask about the captured screen… (Enter to send)"
        } else {
            "Ask during the meeting… (Enter to send, Shift+Enter newline)"
        })
        .label("Message composer")
        .on_edit(|s: &mut LatentState| &mut s.composer)
        .on_submit(|s: &mut LatentState, tx: &mut Tx| s.send_prompt(None, tx))
        .build(k)
        .key("composer-input")
        .grow(1.0)
        .min_w(0.0);

    let action_btn = if s.is_streaming() {
        Button::new("Stop")
            .variant(ButtonVariant::Danger)
            .control_size(ControlSize::Regular)
            .on_press(|s: &mut LatentState| s.stop_stream())
            .build(k)
            .key("stop-stream-btn")
    } else {
        Button::new("Send")
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Regular)
            .disabled(s.composer.text.trim().is_empty() && s.attached_image.is_none())
            .on_press(|s: &mut LatentState, tx: &mut Tx| s.send_prompt(None, tx))
            .build(k)
            .key("send-btn")
    };

    row()
        .key("composer-outer")
        .w_full()
        .px(16.0)
        .py(12.0)
        .child(
            row()
                .key("composer-box")
                .w_full()
                .items_center()
                .gap(8.0)
                .px(10.0)
                .py(8.0)
                .radius(14.0)
                .fill(k.c.surface_raised)
                .border(1.0, k.c.border_base)
                .child(cam_btn)
                .child(editor)
                .child(action_btn),
        )
}

fn meeting_panel(s: &LatentState, k: &Kit, layer: &mut Vec<El>) -> El {
    let tr_count = s.active_session().transcript.len();
    let tr_label = if tr_count > 0 {
        format!("Transcript ({tr_count})")
    } else {
        "Transcript".to_string()
    };

    let tabs = row()
        .key("panel-tabs")
        .w_full()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(tab_btn(
            "tab-transcript",
            &tr_label,
            s.drawer_tab == DrawerTab::Transcript,
            k,
            |s: &mut LatentState| s.drawer_tab = DrawerTab::Transcript,
        ))
        .child(tab_btn(
            "tab-context",
            "Context",
            s.drawer_tab == DrawerTab::Context,
            k,
            |s: &mut LatentState| s.drawer_tab = DrawerTab::Context,
        ));

    let body = match s.drawer_tab {
        DrawerTab::Transcript => transcript_tab(s, k, layer),
        DrawerTab::Context => context_tab(s, k),
    };

    col()
        .key("meeting-panel")
        .w(310.0)
        .min_w(280.0)
        .h_full()
        .min_h(0.0)
        .fill(k.c.surface_base)
        .border_sides([0.0, 0.0, 0.0, 1.0], k.c.border_weak)
        .child(tabs)
        .child(body)
}

fn tab_btn(
    key: &'static str,
    title: &str,
    active: bool,
    k: &Kit,
    on_press: fn(&mut LatentState),
) -> El {
    el().key(key)
        .role("tab")
        .label(title.to_string())
        .grow(1.0)
        .center()
        .py(10.0)
        .fill(if active { hexa(0x8b5cf6, 28) } else { Color::TRANSPARENT })
        .border_sides(
            [0.0, 0.0, 2.0, 0.0],
            if active { hex(0x8b5cf6) } else { Color::TRANSPARENT },
        )
        .motion(motion::SNAPPY)
        .on_press(on_press)
        .child(
            text(title.to_string())
                .font(label_style(12.5, 500.0))
                .color(if active { k.c.text_base } else { k.c.text_muted }),
        )
}

fn transcript_tab(s: &LatentState, k: &Kit, layer: &mut Vec<El>) -> El {
    let monitors: Vec<&str> = s
        .audio_caps
        .sources
        .iter()
        .filter(|src| src.kind == "monitor")
        .map(|src| src.label.as_str())
        .collect();
    let mics: Vec<&str> = s
        .audio_caps
        .sources
        .iter()
        .filter(|src| src.kind == "mic")
        .map(|src| src.label.as_str())
        .collect();

    let mon_active = s.active_channels.iter().any(|c| c == "monitor");
    let mic_active = s.active_channels.iter().any(|c| c == "mic");
    let any_active = !s.active_channels.is_empty();

    let mut audio_card = col()
        .key("audio-card")
        .w_full()
        .padding(10.0)
        .gap(8.0)
        .radius(10.0)
        .fill(k.c.surface_raised)
        .border(1.0, k.c.border_weak)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    text(if s.config.stt_mode == "local" {
                        "DUAL AUDIO · LOCAL WHISPER"
                    } else {
                        "DUAL AUDIO · CLOUD STT"
                    })
                    .font(label_style(10.5, 600.0))
                    .color(k.c.text_muted),
                )
                .child(
                    Button::new("↻")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .help("Refresh audio devices")
                        .on_press(|s: &mut LatentState| s.refresh_audio_sources())
                        .build(k)
                        .key("refresh-audio-btn")
                        .label("Refresh audio devices"),
                ),
        );

    if s.audio_caps.sources.is_empty() {
        audio_card = audio_card.child(
            text(
                s.audio_caps
                    .note
                    .clone()
                    .unwrap_or_else(|| "No PipeWire/PulseAudio sources detected.".to_string()),
            )
            .font(label_style(11.5, 400.0))
            .color(k.c.text_faint)
            .wrap()
            .w_full(),
        );
    } else {
        let cur_mon = s
            .audio_caps
            .sources
            .iter()
            .find(|src| src.id == s.selected_monitor)
            .map(|src| src.label.as_str());
        let cur_mic = s
            .audio_caps
            .sources
            .iter()
            .find(|src| src.id == s.selected_mic)
            .map(|src| src.label.as_str());

        if !monitors.is_empty() {
            let mon_select = Select::new("mon-src", &monitors)
                .current(cur_mon)
                .open(s.open_menu == Some(OpenMenu::MonitorSource))
                .on_toggle(|s: &mut LatentState| {
                    s.open_menu = if s.open_menu == Some(OpenMenu::MonitorSource) {
                        None
                    } else {
                        Some(OpenMenu::MonitorSource)
                    };
                })
                .on_close(|s: &mut LatentState| {
                    if s.open_menu == Some(OpenMenu::MonitorSource) {
                        s.open_menu = None;
                    }
                })
                .on_choose(|s: &mut LatentState, label: &str, _: &mut Tx| {
                    if let Some(src) = s
                        .audio_caps
                        .sources
                        .iter()
                        .find(|src| src.kind == "monitor" && src.label == label)
                    {
                        s.selected_monitor = src.id.clone();
                    }
                    s.open_menu = None;
                })
                .build(k, layer)
                .label("System audio source")
                .grow(1.0)
                .min_w(0.0);

            audio_card = audio_card.child(
                col()
                    .w_full()
                    .gap(4.0)
                    .child(
                        text("Others (System Monitor)")
                            .font(label_style(11.0, 600.0))
                            .color(hex(0x22d3ee)),
                    )
                    .child(
                        row()
                            .w_full()
                            .gap(6.0)
                            .items_center()
                            .child(mon_select)
                            .child(
                                Button::new(if mon_active { "Stop" } else { "Start" })
                                    .variant(if mon_active {
                                        ButtonVariant::Danger
                                    } else {
                                        ButtonVariant::Neutral
                                    })
                                    .control_size(ControlSize::Regular)
                                    .on_press(|s: &mut LatentState| s.toggle_audio_channel("monitor"))
                                    .build(k)
                                    .key("toggle-monitor-btn"),
                            ),
                    ),
            );
        }

        if !mics.is_empty() {
            let mic_select = Select::new("mic-src", &mics)
                .current(cur_mic)
                .open(s.open_menu == Some(OpenMenu::MicSource))
                .on_toggle(|s: &mut LatentState| {
                    s.open_menu = if s.open_menu == Some(OpenMenu::MicSource) {
                        None
                    } else {
                        Some(OpenMenu::MicSource)
                    };
                })
                .on_close(|s: &mut LatentState| {
                    if s.open_menu == Some(OpenMenu::MicSource) {
                        s.open_menu = None;
                    }
                })
                .on_choose(|s: &mut LatentState, label: &str, _: &mut Tx| {
                    if let Some(src) = s
                        .audio_caps
                        .sources
                        .iter()
                        .find(|src| src.kind == "mic" && src.label == label)
                    {
                        s.selected_mic = src.id.clone();
                    }
                    s.open_menu = None;
                })
                .build(k, layer)
                .label("Microphone source")
                .grow(1.0)
                .min_w(0.0);

            audio_card = audio_card.child(
                col()
                    .w_full()
                    .gap(4.0)
                    .child(
                        text("You (Microphone)")
                            .font(label_style(11.0, 600.0))
                            .color(hex(0xa78bfa)),
                    )
                    .child(
                        row()
                            .w_full()
                            .gap(6.0)
                            .items_center()
                            .child(mic_select)
                            .child(
                                Button::new(if mic_active { "Stop" } else { "Start" })
                                    .variant(if mic_active {
                                        ButtonVariant::Danger
                                    } else {
                                        ButtonVariant::Neutral
                                    })
                                    .control_size(ControlSize::Regular)
                                    .on_press(|s: &mut LatentState| s.toggle_audio_channel("mic"))
                                    .build(k)
                                    .key("toggle-mic-btn"),
                            ),
                    ),
            );
        }

        audio_card = audio_card.child(
            Button::new(if any_active {
                "Stop All Audio"
            } else {
                "Listen Both (Mic + System)"
            })
            .variant(if any_active {
                ButtonVariant::Danger
            } else {
                ButtonVariant::Contrast
            })
            .control_size(ControlSize::Regular)
            .on_press(|s: &mut LatentState| s.listen_both())
            .build(k)
            .key("listen-both-btn")
            .w_full(),
        );
    }

    if !s.audio_status.is_empty() {
        audio_card = audio_card.child(
            text(s.audio_status.clone())
                .font(label_style(11.0, 500.0))
                .color(hex(0x34d399)),
        );
    }
    if !s.audio_error.is_empty() {
        audio_card = audio_card.child(
            text(s.audio_error.clone())
                .font(label_style(11.0, 400.0))
                .color(hex(0xfca5a5)),
        );
    }

    let include_cb = Checkbox::new(s.config.include_transcript)
        .label("Include transcript in AI prompts")
        .on_toggle(|s: &mut LatentState| {
            s.config.include_transcript = !s.config.include_transcript;
            s.save_config_quiet();
        })
        .build(k)
        .key("include-transcript-cb");

    let mut tr_items = col().key("transcript-items").w_full().gap(6.0);
    if s.active_session().transcript.is_empty() {
        tr_items = tr_items.child(
            el().w_full().py(18.0).px(8.0).center().child(
                text("No transcript yet. Start Mic/System audio above or add a line below.")
                    .font(label_style(12.0, 400.0))
                    .color(k.c.text_faint)
                    .wrap()
                    .w_full()
                    .align(Align::Center),
            ),
        );
    } else {
        for entry in &s.active_session().transcript {
            let color = if entry.speaker == "You" {
                hex(0xa78bfa)
            } else {
                hex(0x22d3ee)
            };
            tr_items = tr_items.child(
                col()
                    .key(format!("tr-{}", entry.id))
                    .w_full()
                    .padding(8.0)
                    .gap(3.0)
                    .radius(8.0)
                    .fill(hexa(0xffffff, 10))
                    .border(1.0, k.c.border_weak)
                    .child(
                        text(entry.speaker.to_uppercase())
                            .font(label_style(10.0, 600.0))
                            .color(color),
                    )
                    .child(
                        text(entry.text.clone())
                            .font(label_style(12.0, 400.0))
                            .color(k.c.text_base)
                            .wrap()
                            .w_full(),
                    ),
            );
        }
    }

    let tr_scroll = el()
        .key("transcript-scroll")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(ScrollSpec { stick_bottom: true })
        .child(tr_items);

    let spk_select = Select::new("manual-speaker", &["Others", "You"])
        .current(Some(s.manual_speaker.as_str()))
        .open(s.open_menu == Some(OpenMenu::ManualSpeaker))
        .on_toggle(|s: &mut LatentState| {
            s.open_menu = if s.open_menu == Some(OpenMenu::ManualSpeaker) {
                None
            } else {
                Some(OpenMenu::ManualSpeaker)
            };
        })
        .on_close(|s: &mut LatentState| {
            if s.open_menu == Some(OpenMenu::ManualSpeaker) {
                s.open_menu = None;
            }
        })
        .on_choose(|s: &mut LatentState, v: &str, _: &mut Tx| {
            s.manual_speaker = v.to_string();
            s.open_menu = None;
        })
        .build(k, layer)
        .key("manual-speaker-select")
        .label("Manual transcript speaker");

    let manual_input = TextInput::new(&s.manual_line)
        .placeholder("Add line…")
        .label("Add transcript line manually")
        .on_edit(|s: &mut LatentState| &mut s.manual_line)
        .on_submit(|s: &mut LatentState, _: &mut Tx| s.add_manual_transcript())
        .build(k)
        .key("manual-line-input")
        .grow(1.0)
        .min_w(0.0);

    let mut panel = col()
        .key("transcript-tab")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .padding(12.0)
        .gap(10.0)
        .child(audio_card)
        .child(include_cb)
        .child(tr_scroll)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .items_center()
                .child(spk_select)
                .child(manual_input),
        );

    if !s.active_session().transcript.is_empty() {
        panel = panel.child(
            Button::new("Clear transcript")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .on_press(|s: &mut LatentState| s.clear_transcript())
                .build(k)
                .key("clear-transcript-btn")
                .w_full(),
        );
    }

    panel
}

fn context_tab(s: &LatentState, k: &Kit) -> El {
    col()
        .key("context-tab")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .child(
            text("MEETING AGENDA / NOTES")
                .font(label_style(10.5, 600.0))
                .color(k.c.text_muted),
        )
        .child(
            TextArea::new(&s.context_edit)
                .rows(12)
                .return_inserts_newline(true)
                .placeholder("Paste agenda, goals, participant roles, resume bullets, or key notes…")
                .label("Meeting agenda and notes")
                .on_edit(|s: &mut LatentState| &mut s.context_edit)
                .build(k)
                .key("context-textarea")
                .w_full()
                .grow(1.0),
        )
        .child(
            Button::new("Save Notes")
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Regular)
                .on_press(|s: &mut LatentState| s.sync_context_from_editor())
                .build(k)
                .key("save-context-btn")
                .w_full(),
        )
        .child(
            text("Sent automatically with every question in this meeting. Saved locally.")
                .font(label_style(11.5, 400.0))
                .color(k.c.text_faint),
        )
}

fn settings_modal(s: &LatentState, k: &Kit, layer: &mut Vec<El>) -> El {
    let prov_label = if s.setup_provider == "openai" {
        "OpenAI"
    } else {
        "Google Gemini"
    };
    let prov_select = Select::new("setup-provider", &["Google Gemini", "OpenAI"])
        .current(Some(prov_label))
        .open(s.open_menu == Some(OpenMenu::SetupProvider))
        .on_toggle(|s: &mut LatentState| {
            s.open_menu = if s.open_menu == Some(OpenMenu::SetupProvider) {
                None
            } else {
                Some(OpenMenu::SetupProvider)
            };
        })
        .on_close(|s: &mut LatentState| {
            if s.open_menu == Some(OpenMenu::SetupProvider) {
                s.open_menu = None;
            }
        })
        .on_choose(|s: &mut LatentState, chosen: &str, _: &mut Tx| {
            s.switch_setup_provider(if chosen == "OpenAI" { "openai" } else { "google" });
        })
        .build(k, layer)
        .label("AI provider");

    let api_input = TextInput::new(&s.setup_api_key)
        .placeholder("Enter API key…")
        .label("API Key")
        .on_edit(|s: &mut LatentState| &mut s.setup_api_key)
        .build(k)
        .key("setup-api-key")
        .grow(1.0)
        .min_w(0.0);

    let model_input = TextInput::new(&s.setup_custom_model)
        .placeholder("gemini-2.5-flash / gpt-4.1-mini")
        .label("Model ID (preset or custom)")
        .on_edit(|s: &mut LatentState| &mut s.setup_custom_model)
        .build(k)
        .key("setup-model")
        .w_full();

    let stt_label = if s.setup_stt_mode == "local" {
        "Local Offline (whisper-cli)"
    } else {
        "Cloud (Active AI Provider)"
    };
    let stt_select = Select::new(
        "setup-stt",
        &["Cloud (Active AI Provider)", "Local Offline (whisper-cli)"],
    )
    .current(Some(stt_label))
    .open(s.open_menu == Some(OpenMenu::SetupSttMode))
    .on_toggle(|s: &mut LatentState| {
        s.open_menu = if s.open_menu == Some(OpenMenu::SetupSttMode) {
            None
        } else {
            Some(OpenMenu::SetupSttMode)
        };
    })
    .on_close(|s: &mut LatentState| {
        if s.open_menu == Some(OpenMenu::SetupSttMode) {
            s.open_menu = None;
        }
    })
    .on_choose(|s: &mut LatentState, chosen: &str, _: &mut Tx| {
        s.setup_stt_mode = if chosen.starts_with("Local") {
            "local".to_string()
        } else {
            "cloud".to_string()
        };
        s.open_menu = None;
    })
    .build(k, layer)
    .label("Speech-to-text engine");

    let chunk_val = ((s.setup_chunk_seconds as f32) - 3.0) / 12.0;
    let chunk_slider = Slider::new("chunk-slider", chunk_val)
        .label(format!("Audio chunk interval ({}s)", s.setup_chunk_seconds))
        .on_change(|s: &mut LatentState, v: f32, _| {
            s.setup_chunk_seconds = (3.0 + v.clamp(0.0, 1.0) * 12.0).round() as u64;
        })
        .build(k);

    let opacity_val = ((s.config.opacity as f32) - 0.5) / 0.5;
    let opacity_slider = Slider::new("opacity-slider", opacity_val)
        .label(format!(
            "Window opacity ({}%)",
            (s.config.opacity * 100.0).round() as u32
        ))
        .on_change_tx(|s: &mut LatentState, v: f32, _, tx: &mut Tx| {
            let op = (0.5 + v.clamp(0.0, 1.0) * 0.5) as f64;
            s.config.opacity = op;
            tx.set_window_opacity(op as f32);
        })
        .build(k);

    let sys_input = TextArea::new(&s.setup_system_prompt)
        .rows(3)
        .return_inserts_newline(true)
        .placeholder("Optional custom meeting assistant instructions…")
        .label("Custom system instructions")
        .on_edit(|s: &mut LatentState| &mut s.setup_system_prompt)
        .build(k)
        .key("setup-sys-prompt")
        .w_full();

    let mut form = col()
        .key("settings-form")
        .w_full()
        .gap(12.0)
        .child(section(k, "AI Provider", prov_select))
        .child(section(
            k,
            if s.setup_provider == "openai" {
                "OpenAI API Key"
            } else {
                "Google Gemini API Key"
            },
            row()
                .w_full()
                .gap(6.0)
                .items_center()
                .child(api_input)
                .child(
                    Button::new(if s.setup_show_key { "Hide" } else { "Show" })
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Regular)
                        .on_press(|s: &mut LatentState| {
                            s.setup_show_key = !s.setup_show_key;
                            s.setup_api_key.set_secure(!s.setup_show_key);
                        })
                        .build(k),
                ),
        ))
        .child(section(k, "Model ID (Preset or Custom)", model_input))
        .child(section(k, "Speech-to-Text Engine", stt_select));

    if s.setup_stt_mode == "local" {
        form = form
            .child(section(
                k,
                "GGML Whisper Model Path",
                TextInput::new(&s.setup_whisper_model)
                    .placeholder("/path/to/ggml-base.en.bin")
                    .on_edit(|s: &mut LatentState| &mut s.setup_whisper_model)
                    .build(k)
                    .w_full(),
            ))
            .child(section(
                k,
                "whisper-cli Binary Path (optional)",
                TextInput::new(&s.setup_whisper_bin)
                    .placeholder(
                        s.runtime
                            .whisper_bin
                            .as_deref()
                            .unwrap_or("whisper-cli on PATH"),
                    )
                    .on_edit(|s: &mut LatentState| &mut s.setup_whisper_bin)
                    .build(k)
                    .w_full(),
            ));
    }

    let info_box = col()
        .w_full()
        .padding(10.0)
        .gap(4.0)
        .radius(8.0)
        .fill(hexa(0xffffff, 10))
        .border(1.0, k.c.border_weak)
        .child(info_line(k, "Platform", &format!("{} ({})", s.runtime.os, s.runtime.session_type)))
        .child(info_line(
            k,
            "Key Storage",
            if s.runtime.secret_storage == "keychain" {
                "OS Keychain (Secret Service)"
            } else {
                "config.json (0600 fallback)"
            },
        ))
        .child(info_line(
            k,
            "Screen Capture",
            s.runtime
                .screen_capture_tool
                .as_deref()
                .unwrap_or("None found (install grim or scrot)"),
        ))
        .child(info_line(
            k,
            "Offline Whisper",
            s.runtime.whisper_bin.as_deref().unwrap_or("Not detected on PATH"),
        ))
        .child(info_line(
            k,
            "Global Shortcut",
            s.runtime
                .shortcut_error
                .as_deref()
                .unwrap_or(&s.runtime.shortcut),
        ));

    form = form
        .child(chunk_slider)
        .child(section(k, "Custom System Instructions", sys_input))
        .child(opacity_slider)
        .child(info_box);

    if let Some(err) = &s.settings_error {
        form = form.child(
            Callout::new()
                .variant(CalloutVariant::Danger)
                .description(err.clone())
                .build(k),
        );
    }

    let dialog = col()
        .key("settings-dialog")
        .w(460.0)
        .h(590.0)
        .max_h(640.0)
        .padding(20.0)
        .gap(14.0)
        .radius(14.0)
        .fill(k.c.surface_float)
        .border(1.0, k.c.border_strong)
        .shadow(16.0, 48.0, hexa(0x000000, 160))
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    text("Settings")
                        .font(label_style(17.0, 600.0))
                        .color(k.c.text_base),
                )
                .child(
                    Button::new("×")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .help("Close settings")
                        .on_press(|s: &mut LatentState| s.settings_open = false)
                        .build(k)
                        .key("settings-close-btn")
                        .label("Close settings"),
                ),
        )
        .child(
            el().key("settings-scroll")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .scroll(ScrollSpec { stick_bottom: false })
                .child(form),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(
                    Button::new("Cancel")
                        .variant(ButtonVariant::Neutral)
                        .on_press(|s: &mut LatentState| s.settings_open = false)
                        .build(k),
                )
                .child(
                    Button::new("Save Configuration")
                        .variant(ButtonVariant::Submit)
                        .on_press(|s: &mut LatentState, tx: &mut Tx| s.save_settings(tx))
                        .build(k)
                        .key("settings-save-btn"),
                ),
        );

    el().key("settings-backdrop")
        .w_full()
        .h_full()
        .absolute(0.0, 0.0)
        .fill(hexa(0x000000, 140))
        .center()
        .modal(true, |s: &mut LatentState| s.settings_open = false)
        .child(dialog)
}

fn section(k: &Kit, title: &str, control: El) -> El {
    col()
        .w_full()
        .gap(5.0)
        .child(
            text(title.to_string())
                .font(label_style(11.0, 600.0))
                .color(k.c.text_muted),
        )
        .child(control)
}

fn info_line(k: &Kit, key: &str, val: &str) -> El {
    row()
        .w_full()
        .gap(6.0)
        .child(
            text(format!("{key}:"))
                .font(label_style(11.5, 600.0))
                .color(k.c.text_muted),
        )
        .child(
            text(val.to_string())
                .font(label_style(11.5, 400.0))
                .color(k.c.text_base)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
}
