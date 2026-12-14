#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod auth;
mod background_notice;
mod command_receipt;
mod file_upload;
mod upload_progress;
mod gateway;
mod device_exec;
mod device_host;
#[cfg(windows)]
mod device_runtime;
#[cfg(windows)]
mod device_workspace;
#[cfg(windows)]
mod local_events;
#[cfg(windows)]
mod device_indicator;
#[cfg(windows)]
mod device_panel;
#[cfg(windows)]
mod device_screenshot;
mod cron_schedule;
mod i18n;
mod icons;
mod local_gateway;
mod ssh;
mod media;
mod pet;
mod pet_egg;
mod pet_life;
mod pet_family;
mod pet_behavior;
mod pet_mind;
mod pet_moves;
mod pet_hd;
mod pet_senses;
mod pet_windows;
mod pet_world;
mod pet_roam;
mod pet_rules;
mod pet_bundle;
mod pet_games;
mod pet_game_files;
mod pet_game_server;
mod reasoning;
mod session;
mod session_activity;
mod session_colors;
mod session_timing;
mod session_todos;
mod settings;
mod style;
#[cfg(windows)]
mod terminal_appearance;
mod theme;
mod theme_package;
mod voice;
mod voice_audio;
mod voice_live;
mod wallpapers;
mod winter;
mod ambience;
mod seasons;
mod xiaoke;
mod abyss;
mod cloud_post;

use anyhow::Result;
use gpui::{AppContext, KeyBinding, Size, Styled, TitlebarOptions, WindowOptions, px};
use gpui_component::Root;

gpui::actions!(
    hermes_lite,
    [
        SendMessage,
        NewChat,
        CloseChatTab,
        ReopenChatTab,
        OpenTranscriptFind,
        CloseTranscriptFind,
        NextTranscriptHit,
        PreviousTranscriptHit,
        CloseImagePreview,
        PreviousPreviewImage,
        NextPreviewImage,
        FocusTurnRail,
        TogglePalette,
        ClosePalette,
        NextPalette,
        PreviousPalette,
        CommitPalette,
        NextChatTab,
        PreviousChatTab,
        ToggleSettings,
        CloseSettings,
        ToggleFiles,
        CloseFiles,
        SaveWorkspaceFile,
        ToggleReview,
        CloseReview,
        CloseCron,
        CloseAgents,
        CloseProfileEditor,
        CloseSessionDialog,
        SaveProfileSoul,
        DeferClarify,
        SubmitClarify,
        CloseRewrite,
        SubmitRewrite,
        PreviousCompletion,
        NextCompletion,
        AcceptCompletion,
        CloseCompletion,
        CloseQueueEdit,
        SaveQueueEdit
    ]
);

/// Seconds of inactivity after which the text caret stops blinking.
const CARET_BLINK_SECS: u64 = 5;

fn main() -> Result<()> {
    #[cfg(windows)]
    match std::env::args_os().nth(1).as_deref().and_then(std::ffi::OsStr::to_str) {
        Some("--lite-event") => return local_events::cli(),
        Some("--device-cua-serve") => return device_runtime::serve_cursor(),
        Some("--device-screenshot-args") => return device_screenshot::convert_request(),
        Some("--device-screenshot-result") => {
            return device_screenshot::forward(&std::env::args().nth(2).unwrap_or_default());
        }
        Some("--device-double-click-args") => {
            let mut args: serde_json::Map<String, serde_json::Value> =
                serde_json::from_reader(std::io::stdin().lock())?;
            if args.get("button").and_then(|b| b.as_str()) == Some("left") {
                args.remove("button");
            }
            serde_json::to_writer(std::io::stdout().lock(), &args)?;
            return Ok(());
        }
        _ => {}
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let handle = runtime.handle().clone();
    #[cfg(windows)]
    handle.spawn(device_workspace::close_idle_display());
    gpui_platform::application()
        .with_assets(icons::Icons)
        .run(move |cx| {
            #[cfg(not(windows))]
            cx.set_app_identity(
                "io.github.hejuntt1014.hermes-desktop-lite",
                "Hermes Desktop Lite",
            );
            let settings = settings::Settings::load();
            gpui_component::init(cx);
            // Each caret blink redraws the whole window. Stop blinking (caret stays
            // visible) a few seconds after the last keystroke, focus or move, so a
            // focused composer does not keep the window repainting while idle.
            gpui_component::Theme::update(cx, |theme| {
                theme.cursor_blink = gpui_component::input::CursorBlink::blinking(
                    std::time::Duration::from_millis(500),
                )
                .with_idle_timeout(std::time::Duration::from_secs(CARET_BLINK_SECS));
            });
            i18n::apply(
                settings
                    .as_ref()
                    .map(|s| s.display.language)
                    .unwrap_or_default(),
            );
            let (open_find, next_find, previous_find) = if cfg!(target_os = "macos") {
                ("cmd-f", "cmd-g", "cmd-shift-g")
            } else {
                ("ctrl-f", "ctrl-g", "ctrl-shift-g")
            };
            let (open_palette, alternate_palette) = if cfg!(target_os = "macos") {
                ("cmd-k", "cmd-p")
            } else {
                ("ctrl-k", "ctrl-p")
            };
            let mut palette_keys = Vec::new();
            for key in [open_palette, alternate_palette] {
                for context in [
                    "HermesLite",
                    "HermesComposer > Input",
                    "HermesFindInput > Input",
                    "HermesPaletteInput > Input",
                ] {
                    palette_keys.push(KeyBinding::new(key, TogglePalette, Some(context)));
                }
            }
            cx.bind_keys(palette_keys);
            let settings_key = if cfg!(target_os = "macos") {
                "cmd-,"
            } else {
                "ctrl-,"
            };
            cx.bind_keys([
                KeyBinding::new(settings_key, ToggleSettings, Some("HermesLite")),
                KeyBinding::new("escape", CloseSettings, Some("HermesSettingsOpen")),
                KeyBinding::new("escape", CloseSettings, Some("HermesSettings > Input")),
                KeyBinding::new("ctrl-tab", NextChatTab, Some("HermesLite")),
                KeyBinding::new("ctrl-shift-tab", PreviousChatTab, Some("HermesLite")),
                KeyBinding::new("escape", ClosePalette, Some("HermesPaletteOpen")),
                KeyBinding::new("enter", CommitPalette, Some("HermesPaletteInput > Input")),
                KeyBinding::new("down", NextPalette, Some("HermesPaletteInput > Input")),
                KeyBinding::new("up", PreviousPalette, Some("HermesPaletteInput > Input")),
                KeyBinding::new("alt-t", FocusTurnRail, Some("HermesLite")),
                KeyBinding::new("ctrl-shift-e", ToggleFiles, Some("HermesLite")),
                KeyBinding::new("escape", CloseFiles, Some("HermesFilesOpen")),
                KeyBinding::new("escape", CloseFiles, Some("HermesFilesOpen > Input")),
                KeyBinding::new(
                    if cfg!(target_os = "macos") {
                        "cmd-s"
                    } else {
                        "ctrl-s"
                    },
                    SaveWorkspaceFile,
                    Some("HermesFilesOpen"),
                ),
                KeyBinding::new("escape", CloseReview, Some("HermesReviewOpen")),
                KeyBinding::new("escape", CloseCron, Some("HermesCronOpen")),
                KeyBinding::new("escape", CloseCron, Some("HermesCronOpen > Input")),
                KeyBinding::new("escape", CloseAgents, Some("HermesAgentsOpen")),
                KeyBinding::new("escape", CloseAgents, Some("HermesAgentsOpen > Input")),
                KeyBinding::new("escape", CloseProfileEditor, Some("HermesProfilesOpen")),
                KeyBinding::new("escape", CloseSessionDialog, Some("HermesSessionDialog")),
                KeyBinding::new(
                    "escape",
                    CloseSessionDialog,
                    Some("HermesSessionDialog > Input"),
                ),
                KeyBinding::new(
                    "escape",
                    CloseProfileEditor,
                    Some("HermesProfilesOpen > Input"),
                ),
                KeyBinding::new(
                    if cfg!(target_os = "macos") {
                        "cmd-s"
                    } else {
                        "ctrl-s"
                    },
                    SaveProfileSoul,
                    Some("HermesProfilesOpen"),
                ),
                KeyBinding::new(
                    if cfg!(target_os = "macos") {
                        "cmd-s"
                    } else {
                        "ctrl-s"
                    },
                    SaveProfileSoul,
                    Some("HermesProfilesOpen > Input"),
                ),
                KeyBinding::new("escape", CloseRewrite, Some("HermesRewriteOpen")),
                KeyBinding::new("escape", CloseRewrite, Some("HermesRewriteInput > Input")),
                KeyBinding::new("escape", CloseQueueEdit, Some("HermesQueueEditOpen")),
                KeyBinding::new("escape", CloseQueueEdit, Some("HermesQueueEditor > Input")),
                KeyBinding::new(
                    if cfg!(target_os = "macos") {
                        "cmd-enter"
                    } else {
                        "ctrl-enter"
                    },
                    SaveQueueEdit,
                    Some("HermesQueueEditor > Input"),
                ),
                KeyBinding::new(
                    if cfg!(target_os = "macos") {
                        "cmd-enter"
                    } else {
                        "ctrl-enter"
                    },
                    SubmitRewrite,
                    Some("HermesRewriteInput > Input"),
                ),
                KeyBinding::new("escape", DeferClarify, Some("HermesClarifyOpen")),
                KeyBinding::new("escape", DeferClarify, Some("HermesClarifyInput > Input")),
                KeyBinding::new(
                    if cfg!(target_os = "macos") {
                        "cmd-enter"
                    } else {
                        "ctrl-enter"
                    },
                    SubmitClarify,
                    Some("HermesClarifyOpen"),
                ),
                KeyBinding::new(
                    if cfg!(target_os = "macos") {
                        "cmd-enter"
                    } else {
                        "ctrl-enter"
                    },
                    SubmitClarify,
                    Some("HermesClarifyInput > Input"),
                ),
                KeyBinding::new(
                    next_find,
                    ToggleReview,
                    Some("HermesLite && !HermesFindOpen && !HermesPaletteOpen"),
                ),
                KeyBinding::new(open_find, OpenTranscriptFind, Some("HermesLite")),
                KeyBinding::new(
                    open_find,
                    OpenTranscriptFind,
                    Some("HermesComposer > Input"),
                ),
                KeyBinding::new(
                    open_find,
                    OpenTranscriptFind,
                    Some("HermesFindInput > Input"),
                ),
                KeyBinding::new(next_find, NextTranscriptHit, Some("HermesFindOpen")),
                KeyBinding::new(previous_find, PreviousTranscriptHit, Some("HermesFindOpen")),
                KeyBinding::new("escape", CloseTranscriptFind, Some("HermesFindOpen")),
                KeyBinding::new("escape", CloseImagePreview, Some("HermesImagePreview")),
                KeyBinding::new("left", PreviousPreviewImage, Some("HermesImagePreview")),
                KeyBinding::new("right", NextPreviewImage, Some("HermesImagePreview")),
                KeyBinding::new("enter", NextTranscriptHit, Some("HermesFindInput > Input")),
                KeyBinding::new(
                    "shift-enter",
                    PreviousTranscriptHit,
                    Some("HermesFindInput > Input"),
                ),
                KeyBinding::new(
                    if cfg!(target_os = "macos") {
                        "cmd-enter"
                    } else {
                        "ctrl-enter"
                    },
                    SendMessage,
                    Some("HermesComposer > Input"),
                ),
                KeyBinding::new("enter", SendMessage, Some("HermesComposer > Input")),
                KeyBinding::new(
                    "up",
                    PreviousCompletion,
                    Some("HermesCompletionOpen > Input"),
                ),
                KeyBinding::new("down", NextCompletion, Some("HermesCompletionOpen > Input")),
                KeyBinding::new(
                    "tab",
                    AcceptCompletion,
                    Some("HermesCompletionOpen > Input"),
                ),
                KeyBinding::new(
                    "escape",
                    CloseCompletion,
                    Some("HermesCompletionOpen > Input"),
                ),
                KeyBinding::new(
                    "shift-enter",
                    gpui_component::input::Enter {
                        secondary: false,
                        shift: true,
                    },
                    Some("HermesComposer > Input"),
                ),
                KeyBinding::new(
                    if cfg!(target_os = "macos") {
                        "cmd-n"
                    } else {
                        "ctrl-n"
                    },
                    NewChat,
                    Some("HermesLite"),
                ),
                KeyBinding::new(
                    if cfg!(target_os = "macos") {
                        "cmd-t"
                    } else {
                        "ctrl-t"
                    },
                    NewChat,
                    Some("HermesLite"),
                ),
                KeyBinding::new(
                    if cfg!(target_os = "macos") {
                        "cmd-w"
                    } else {
                        "ctrl-w"
                    },
                    CloseChatTab,
                    Some("HermesLite"),
                ),
                KeyBinding::new(
                    if cfg!(target_os = "macos") {
                        "cmd-shift-t"
                    } else {
                        "ctrl-shift-t"
                    },
                    ReopenChatTab,
                    Some("HermesLite"),
                ),
            ]);
            #[cfg(not(target_os = "macos"))]
            cx.bind_keys([
                KeyBinding::new(
                    "ctrl-home",
                    gpui_component::input::MoveToStart,
                    Some("HermesComposer > Input"),
                ),
                KeyBinding::new(
                    "ctrl-end",
                    gpui_component::input::MoveToEnd,
                    Some("HermesComposer > Input"),
                ),
                KeyBinding::new(
                    "ctrl-shift-home",
                    gpui_component::input::SelectToStart,
                    Some("HermesComposer > Input"),
                ),
                KeyBinding::new(
                    "ctrl-shift-end",
                    gpui_component::input::SelectToEnd,
                    Some("HermesComposer > Input"),
                ),
            ]);
            let bounds = app::initial_window_bounds(
                settings.as_ref().ok().and_then(|settings| settings.window),
                cx,
            );
            let result = cx.open_window(
                WindowOptions {
                    window_bounds: Some(bounds),
                    window_min_size: Some(Size::new(px(540.), px(420.))),
                    window_background: settings
                        .as_ref()
                        .ok()
                        .map(|settings| &settings.display)
                        .unwrap_or(&settings::DisplayPreferences::default())
                        .window_background(),
                    #[cfg(target_os = "linux")]
                    window_decorations: Some(gpui::WindowDecorations::Client),
                    #[cfg(target_os = "linux")]
                    app_id: Some("io.github.hejuntt1014.hermes-desktop-lite".into()),
                    titlebar: Some(TitlebarOptions {
                        appears_transparent: cfg!(target_os = "windows"),
                        title: Some("Hermes Desktop Lite".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |window, cx| {
                    let view = cx.new(|cx| app::Desktop::new(handle, settings, window, cx));
                    let stage = cx.new(|cx| app::Stage::new(view, window, cx));
                    cx.new(|cx| Root::new(stage, window, cx).bg(gpui::transparent_black()))
                },
            );
            match result {
                Ok(main_window) => {
                    cx.on_window_closed(move |cx, closed| {
                        if closed == main_window.window_id() {
                            cx.quit();
                        }
                    }).detach();
                }
                Err(error) => {
                    eprintln!("{error:#}");
                    cx.quit();
                }
            }
        });
    Ok(())
}

fn encode_path(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}
