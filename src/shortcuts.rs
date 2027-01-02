use eframe::egui::{self, Key};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShortcutAction {
    TogglePause,
    Stop,
    Seek(f64),
    FrameStep,
    FrameBackStep,
    VolumeDelta(f64),
    ToggleMute,
    SpeedDelta(f64),
    ResetSpeed,
    ToggleFullscreen,
    ExitFullscreen,
    TogglePlaylist,
    ToggleAlwaysOnTop,
    CycleHwdec,
    OpenFile,
    OpenFolder,
    PrevTrack,
    NextTrack,
    // v0.2 additions
    CycleSubTrack,
    CycleAudioTrack,
    ToggleSubVisibility,
    SubDelayDelta(f64),
    ResetSubDelay,
    LoadExternalSub,
    SetLoopA,
    SetLoopB,
    ClearLoop,
    Screenshot,
    Rotate90,
}

/// Maps keyboard input to classic PotPlayer-compatible shortcuts.
pub fn poll_shortcut(ctx: &egui::Context) -> Option<ShortcutAction> {
    if ctx.wants_keyboard_input() {
        return None;
    }

    ctx.input(|input| {
        let ctrl = input.modifiers.ctrl || input.modifiers.command;
        let shift = input.modifiers.shift;
        let alt = input.modifiers.alt;

        if ctrl && input.key_pressed(Key::O) {
            return Some(ShortcutAction::OpenFile);
        }
        if ctrl && input.key_pressed(Key::D) {
            return Some(ShortcutAction::OpenFolder);
        }
        if ctrl && input.key_pressed(Key::T) {
            return Some(ShortcutAction::ToggleAlwaysOnTop);
        }
        if ctrl && input.key_pressed(Key::H) {
            return Some(ShortcutAction::CycleHwdec);
        }
        if ctrl && (input.key_pressed(Key::E) || input.key_pressed(Key::S)) {
            return Some(ShortcutAction::Screenshot);
        }
        if ctrl && input.key_pressed(Key::R) {
            return Some(ShortcutAction::Rotate90);
        }
        if alt && input.key_pressed(Key::A) {
            return Some(ShortcutAction::CycleAudioTrack);
        }
        if alt && input.key_pressed(Key::O) {
            return Some(ShortcutAction::LoadExternalSub);
        }
        if alt && input.key_pressed(Key::Enter) {
            return Some(ShortcutAction::ToggleFullscreen);
        }

        if input.key_pressed(Key::Space) {
            return Some(ShortcutAction::TogglePause);
        }
        if input.key_pressed(Key::Enter) && !alt {
            return Some(ShortcutAction::ToggleFullscreen);
        }
        if input.key_pressed(Key::F11) {
            return Some(ShortcutAction::ToggleFullscreen);
        }
        if input.key_pressed(Key::Escape) {
            return Some(ShortcutAction::ExitFullscreen);
        }
        if input.key_pressed(Key::F6) || input.key_pressed(Key::L) {
            return Some(ShortcutAction::TogglePlaylist);
        }
        if input.key_pressed(Key::F4) && !alt {
            return Some(ShortcutAction::Stop);
        }
        if input.key_pressed(Key::M) && !ctrl {
            return Some(ShortcutAction::ToggleMute);
        }

        // Subtitle controls
        if input.key_pressed(Key::V) && !ctrl {
            return Some(ShortcutAction::ToggleSubVisibility);
        }
        if input.key_pressed(Key::S) && !ctrl && !alt {
            return Some(ShortcutAction::CycleSubTrack);
        }
        if input.key_pressed(Key::Comma) {
            return Some(ShortcutAction::SubDelayDelta(-0.1));
        }
        if input.key_pressed(Key::Period) {
            return Some(ShortcutAction::SubDelayDelta(0.1));
        }
        if input.key_pressed(Key::Slash) {
            return Some(ShortcutAction::ResetSubDelay);
        }

        // A-B Loop
        if input.key_pressed(Key::OpenBracket) {
            return Some(ShortcutAction::SetLoopA);
        }
        if input.key_pressed(Key::CloseBracket) {
            return Some(ShortcutAction::SetLoopB);
        }
        if input.key_pressed(Key::Backslash) {
            return Some(ShortcutAction::ClearLoop);
        }

        // Seeking (PotPlayer: Left/Right 5s, Shift 30s, Ctrl 60s)
        if input.key_pressed(Key::ArrowLeft) {
            let step = if ctrl {
                -60.0
            } else if shift {
                -30.0
            } else {
                -5.0
            };
            return Some(ShortcutAction::Seek(step));
        }
        if input.key_pressed(Key::ArrowRight) {
            let step = if ctrl {
                60.0
            } else if shift {
                30.0
            } else {
                5.0
            };
            return Some(ShortcutAction::Seek(step));
        }

        // Frame step (PotPlayer: D prev, F next)
        if input.key_pressed(Key::F) && !ctrl {
            return Some(ShortcutAction::FrameStep);
        }
        if input.key_pressed(Key::D) && !ctrl {
            return Some(ShortcutAction::FrameBackStep);
        }

        // Volume (Up/Down ±5%)
        if input.key_pressed(Key::ArrowUp) {
            return Some(ShortcutAction::VolumeDelta(5.0));
        }
        if input.key_pressed(Key::ArrowDown) {
            return Some(ShortcutAction::VolumeDelta(-5.0));
        }

        // Speed (PotPlayer: Z reset, X slower, C faster)
        if input.key_pressed(Key::Z) && !ctrl {
            return Some(ShortcutAction::ResetSpeed);
        }
        if input.key_pressed(Key::X) && !ctrl {
            return Some(ShortcutAction::SpeedDelta(-0.1));
        }
        if input.key_pressed(Key::C) && !ctrl {
            return Some(ShortcutAction::SpeedDelta(0.1));
        }

        // Playlist track navigation
        if input.key_pressed(Key::PageUp) {
            return Some(ShortcutAction::PrevTrack);
        }
        if input.key_pressed(Key::PageDown) {
            return Some(ShortcutAction::NextTrack);
        }

        None
    })
}
