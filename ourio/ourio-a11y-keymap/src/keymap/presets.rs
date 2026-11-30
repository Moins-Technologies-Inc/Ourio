//! Complete stock Zellij `0.46.1` keybind presets (`default` and `unlock-first`).
//!
//! `shared_*` blocks are placed before mode-specific blocks so mode-specific
//! bindings take precedence over shared defaults, matching Zellij `0.46.1` runtime behavior.

/// Stock Zellij `0.46.1` `default` preset (`zellij setup --dump-keybinds default`).
pub(crate) const DEFAULT_PRESET_KDL: &str = r#"
keybinds {
    shared_except "locked" {
        bind "{primary} g" { SwitchToMode "Locked"; }
        bind "{primary} q" { Quit; }
        bind "{secondary} f" { ToggleFloatingPanes; }
        bind "{secondary} n" { NewPane; }
        bind "{secondary} i" { MoveTab "Left"; }
        bind "{secondary} o" { MoveTab "Right"; }
        bind "{secondary} h" "{secondary} Left" { MoveFocusOrTab "Left"; }
        bind "{secondary} l" "{secondary} Right" { MoveFocusOrTab "Right"; }
        bind "{secondary} j" "{secondary} Down" { MoveFocus "Down"; }
        bind "{secondary} k" "{secondary} Up" { MoveFocus "Up"; }
        bind "{secondary} =" "{secondary} +" { Resize "Increase"; }
        bind "{secondary} -" { Resize "Decrease"; }
        bind "{secondary} [" { PreviousSwapLayout; }
        bind "{secondary} ]" { NextSwapLayout; }
        bind "{secondary} p" { TogglePaneInGroup; }
        bind "{secondary} Shift p" { ToggleGroupMarking; }
    }
    shared_except "normal" "locked" {
        bind "Enter" "Esc" { SwitchToMode "Normal"; }
    }
    shared_except "pane" "locked" {
        bind "{primary} p" { SwitchToMode "Pane"; }
    }
    shared_except "resize" "locked" {
        bind "{primary} n" { SwitchToMode "Resize"; }
    }
    shared_except "scroll" "locked" {
        bind "{primary} s" { SwitchToMode "Scroll"; }
    }
    shared_except "session" "locked" {
        bind "{primary} o" { SwitchToMode "Session"; }
    }
    shared_except "tab" "locked" {
        bind "{primary} t" { SwitchToMode "Tab"; }
    }
    shared_except "move" "locked" {
        bind "{primary} h" { SwitchToMode "Move"; }
    }
    shared_except "tmux" "locked" {
        bind "{primary} b" { SwitchToMode "Tmux"; }
    }
    normal {
    }
    locked {
        bind "{primary} g" { SwitchToMode "Normal"; }
    }
    resize {
        bind "{primary} n" { SwitchToMode "Normal"; }
        bind "h" "Left" { Resize "Increase Left"; }
        bind "j" "Down" { Resize "Increase Down"; }
        bind "k" "Up" { Resize "Increase Up"; }
        bind "l" "Right" { Resize "Increase Right"; }
        bind "H" { Resize "Decrease Left"; }
        bind "J" { Resize "Decrease Down"; }
        bind "K" { Resize "Decrease Up"; }
        bind "L" { Resize "Decrease Right"; }
        bind "=" "+" { Resize "Increase"; }
        bind "-" { Resize "Decrease"; }
    }
    pane {
        bind "{primary} p" { SwitchToMode "Normal"; }
        bind "h" "Left" { MoveFocus "Left"; }
        bind "l" "Right" { MoveFocus "Right"; }
        bind "j" "Down" { MoveFocus "Down"; }
        bind "k" "Up" { MoveFocus "Up"; }
        bind "p" { SwitchFocus; }
        bind ";" { FocusLastPane; }
        bind "n" { NewPane; SwitchToMode "Normal"; }
        bind "a" { NewFloatingPane; SwitchToMode "Normal"; }
        bind "d" { NewPane "Down"; SwitchToMode "Normal"; }
        bind "r" { NewPane "Right"; SwitchToMode "Normal"; }
        bind "s" { NewPane "stacked"; SwitchToMode "Normal"; }
        bind "Shift s" { ToggleStackListOrientation; SwitchToMode "Normal"; }
        bind "x" { CloseFocus; SwitchToMode "Normal"; }
        bind "f" { ToggleFocusFullscreen; SwitchToMode "Normal"; }
        bind "Shift f" { ToggleFocusNoUiFullscreen; SwitchToMode "Normal"; }
        bind "z" { TogglePaneFrames; SwitchToMode "Normal"; }
        bind "Shift z" { ToggleBars; SwitchToMode "Normal"; }
        bind "w" { ToggleFloatingPanes; SwitchToMode "Normal"; }
        bind "e" { TogglePaneEmbedOrFloating; SwitchToMode "Normal"; }
        bind "c" { SwitchToMode "RenamePane"; PaneNameInput 0; }
        bind "i" { TogglePanePinned; SwitchToMode "Normal"; }
        bind "u" { MutePane; SwitchToMode "Normal"; }
        bind "g" { IgnorePaneOutput; SwitchToMode "Normal"; }
        bind "v" { WatchPane; SwitchToMode "Normal"; }
    }
    move {
        bind "{primary} h" { SwitchToMode "Normal"; }
        bind "n" "Tab" { MovePane; }
        bind "p" { MovePaneBackwards; }
        bind "h" "Left" { MovePane "Left"; }
        bind "j" "Down" { MovePane "Down"; }
        bind "k" "Up" { MovePane "Up"; }
        bind "l" "Right" { MovePane "Right"; }
    }
    tab {
        bind "{primary} t" { SwitchToMode "Normal"; }
        bind "r" { SwitchToMode "RenameTab"; TabNameInput 0; }
        bind "h" "Left" "Up" "k" { GoToPreviousTab; }
        bind "l" "Right" "Down" "j" { GoToNextTab; }
        bind "n" { NewTab; SwitchToMode "Normal"; }
        bind "x" { CloseTab; SwitchToMode "Normal"; }
        bind "s" { ToggleActiveSyncTab; SwitchToMode "Normal"; }
        bind "b" { BreakPane; SwitchToMode "Normal"; }
        bind "]" { BreakPaneRight; SwitchToMode "Normal"; }
        bind "[" { BreakPaneLeft; SwitchToMode "Normal"; }
        bind "1" { GoToTab 1; SwitchToMode "Normal"; }
        bind "2" { GoToTab 2; SwitchToMode "Normal"; }
        bind "3" { GoToTab 3; SwitchToMode "Normal"; }
        bind "4" { GoToTab 4; SwitchToMode "Normal"; }
        bind "5" { GoToTab 5; SwitchToMode "Normal"; }
        bind "6" { GoToTab 6; SwitchToMode "Normal"; }
        bind "7" { GoToTab 7; SwitchToMode "Normal"; }
        bind "8" { GoToTab 8; SwitchToMode "Normal"; }
        bind "9" { GoToTab 9; SwitchToMode "Normal"; }
        bind "Tab" { ToggleTab; }
        bind "Space" { NextSwapLayout; }
        bind "Shift Space" { PreviousSwapLayout; }
        bind "u" { MuteTab; SwitchToMode "Normal"; }
    }
    scroll {
        bind "{primary} s" { SwitchToMode "Normal"; }
        bind "e" { EditScrollback; SwitchToMode "Normal"; }
        bind "s" { SwitchToMode "EnterSearch"; SearchInput 0; }
        bind "Ctrl c" { ScrollToBottom; SwitchToMode "Normal"; }
        bind "j" "Down" { ScrollDown; }
        bind "k" "Up" { ScrollUp; }
        bind "Ctrl f" "PageDown" "Right" "l" { PageScrollDown; }
        bind "Ctrl b" "PageUp" "Left" "h" { PageScrollUp; }
        bind "d" { HalfPageScrollDown; }
        bind "u" { HalfPageScrollUp; }
        bind "[" { ScrollToPreviousPrompt; }
        bind "]" { ScrollToNextPrompt; }
        bind "m" { SelectCommandAtScrollPosition; }
        bind "c" { CopyLastCommandOutput; SwitchToMode "Normal"; }
    }
    search {
        bind "{primary} s" { SwitchToMode "Normal"; }
        bind "Ctrl c" { ScrollToBottom; SwitchToMode "Normal"; }
        bind "j" "Down" { ScrollDown; }
        bind "k" "Up" { ScrollUp; }
        bind "Ctrl f" "PageDown" "Right" "l" { PageScrollDown; }
        bind "Ctrl b" "PageUp" "Left" "h" { PageScrollUp; }
        bind "d" { HalfPageScrollDown; }
        bind "u" { HalfPageScrollUp; }
        bind "[" { ScrollToPreviousPrompt; }
        bind "]" { ScrollToNextPrompt; }
        bind "m" { SelectCommandAtScrollPosition; }
        bind "n" { Search "down"; }
        bind "p" { Search "up"; }
        bind "c" { SearchToggleOption "CaseSensitivity"; }
        bind "w" { SearchToggleOption "Wrap"; }
        bind "o" { SearchToggleOption "WholeWord"; }
    }
    entersearch {
        bind "Ctrl c" "Esc" { SwitchToMode "Scroll"; }
        bind "Enter" { SwitchToMode "Search"; }
    }
    renametab {
        bind "Ctrl c" { SwitchToMode "Normal"; }
        bind "Esc" { UndoRenameTab; SwitchToMode "Tab"; }
    }
    renamepane {
        bind "Ctrl c" { SwitchToMode "Normal"; }
        bind "Esc" { UndoRenamePane; SwitchToMode "Pane"; }
    }
    renamesession {
        bind "Ctrl c" { SwitchToMode "Normal"; }
        bind "Esc" { UndoRenameSession; SwitchToMode "Session"; }
    }
    session {
        bind "{primary} o" { SwitchToMode "Normal"; }
        bind "{primary} s" { SwitchToMode "Scroll"; }
        bind "d" { Detach; }
        bind "i" { ToggleSessionCard; SwitchToMode "Normal"; }
        bind "r" { SwitchToMode "RenameSession"; SessionNameInput 0; }
        bind "]" { FocusHostSession; SwitchToMode "Normal"; }
        bind "[" { FocusGuestSession; SwitchToMode "Normal"; }
        bind "f" { ToggleHostFullscreen; SwitchToMode "Normal"; }
        bind "u" { MuteSession; SwitchToMode "Normal"; }
        bind "Tab" { ToggleSession; SwitchToMode "Normal"; }
        bind "Left" { GoToPreviousSession; SwitchToMode "Normal"; }
        bind "Right" { GoToNextSession; SwitchToMode "Normal"; }
        bind "n" { GoToNextAttention; SwitchToMode "Normal"; }
        bind "w" { LaunchOrFocusPlugin "session-manager"; SwitchToMode "Normal"; }
        bind "c" { LaunchOrFocusPlugin "configuration"; SwitchToMode "Normal"; }
        bind "p" { LaunchOrFocusPlugin "plugin-manager"; SwitchToMode "Normal"; }
        bind "a" { LaunchOrFocusPlugin "zellij:about"; SwitchToMode "Normal"; }
        bind "s" { LaunchOrFocusPlugin "zellij:share"; SwitchToMode "Normal"; }
        bind "l" { LaunchOrFocusPlugin "zellij:layout-manager"; SwitchToMode "Normal"; }
    }
    tmux {
        bind "[" { SwitchToMode "Scroll"; }
        bind "{primary} b" { Write 2; SwitchToMode "Normal"; }
        bind "\"" { NewPane "Down"; SwitchToMode "Normal"; }
        bind "%" { NewPane "Right"; SwitchToMode "Normal"; }
        bind "z" { ToggleFocusFullscreen; SwitchToMode "Normal"; }
        bind "c" { NewTab; SwitchToMode "Normal"; }
        bind "," { SwitchToMode "RenameTab"; }
        bind "p" { GoToPreviousTab; SwitchToMode "Normal"; }
        bind "n" { GoToNextTab; SwitchToMode "Normal"; }
        bind "Left" { MoveFocus "Left"; SwitchToMode "Normal"; }
        bind "Right" { MoveFocus "Right"; SwitchToMode "Normal"; }
        bind "Down" { MoveFocus "Down"; SwitchToMode "Normal"; }
        bind "Up" { MoveFocus "Up"; SwitchToMode "Normal"; }
        bind "h" { MoveFocus "Left"; SwitchToMode "Normal"; }
        bind "l" { MoveFocus "Right"; SwitchToMode "Normal"; }
        bind "j" { MoveFocus "Down"; SwitchToMode "Normal"; }
        bind "k" { MoveFocus "Up"; SwitchToMode "Normal"; }
        bind "o" { FocusNextPane; }
        bind "d" { Detach; }
        bind "Space" { NextSwapLayout; }
        bind "x" { CloseFocus; SwitchToMode "Normal"; }
    }
}
"#;

/// Stock Zellij `0.46.1` `unlock-first` preset (`zellij setup --dump-keybinds unlock-first`).
pub(crate) const UNLOCK_FIRST_PRESET_KDL: &str = r#"
keybinds {
    shared_except "locked" "renametab" "renamepane" "renamesession" {
        bind "{unlock}" { SwitchToMode "Locked"; }
        bind "{primary} q" { Quit; }
        bind "Enter" { SwitchToMode "Locked"; }
    }
    shared_except "renamepane" "renametab" "renamesession" "entersearch" "locked" {
        bind "esc" { SwitchToMode "locked"; }
    }
    shared_among "normal" "locked" {
        bind "{secondary} n" { NewPane; }
        bind "{secondary} f" { ToggleFloatingPanes; }
        bind "{secondary} i" { MoveTab "Left"; }
        bind "{secondary} o" { MoveTab "Right"; }
        bind "{secondary} h" "{secondary} Left" { MoveFocusOrTab "Left"; }
        bind "{secondary} l" "{secondary} Right" { MoveFocusOrTab "Right"; }
        bind "{secondary} j" "{secondary} Down" { MoveFocus "Down"; }
        bind "{secondary} k" "{secondary} Up" { MoveFocus "Up"; }
        bind "{secondary} =" "{secondary} +" { Resize "Increase"; }
        bind "{secondary} -" { Resize "Decrease"; }
        bind "{secondary} [" { PreviousSwapLayout; }
        bind "{secondary} ]" { NextSwapLayout; }
        bind "{secondary} p" { TogglePaneInGroup; }
        bind "{secondary} Shift p" { ToggleGroupMarking; }
    }
    shared_except "pane" "locked" "renametab" "renamepane" "renamesession" "entersearch" {
        bind "p" { SwitchToMode "Pane"; }
    }
    shared_except "resize" "locked" "renametab" "renamepane" "renamesession" "entersearch" {
        bind "r" { SwitchToMode "Resize"; }
    }
    shared_except "scroll" "locked" "renametab" "renamepane" "renamesession" "entersearch" {
        bind "s" { SwitchToMode "Scroll"; }
    }
    shared_except "session" "locked" "renametab" "renamepane" "renamesession" "entersearch" {
        bind "o" { SwitchToMode "Session"; }
    }
    shared_except "tab" "locked" "renametab" "renamepane" "renamesession" "entersearch" {
        bind "t" { SwitchToMode "Tab"; }
    }
    shared_except "move" "locked" "renametab" "renamepane" "renamesession" "entersearch" {
        bind "m" { SwitchToMode "Move"; }
    }
    normal {
    }
    locked {
        bind "{unlock}" { SwitchToMode "Normal"; }
    }
    resize {
        bind "r" { SwitchToMode "Normal"; }
        bind "h" "Left" { Resize "Increase Left"; }
        bind "j" "Down" { Resize "Increase Down"; }
        bind "k" "Up" { Resize "Increase Up"; }
        bind "l" "Right" { Resize "Increase Right"; }
        bind "H" { Resize "Decrease Left"; }
        bind "J" { Resize "Decrease Down"; }
        bind "K" { Resize "Decrease Up"; }
        bind "L" { Resize "Decrease Right"; }
        bind "=" "+" { Resize "Increase"; }
        bind "-" { Resize "Decrease"; }
    }
    pane {
        bind "p" { SwitchToMode "Normal"; }
        bind "h" "Left" { MoveFocus "Left"; }
        bind "l" "Right" { MoveFocus "Right"; }
        bind "j" "Down" { MoveFocus "Down"; }
        bind "k" "Up" { MoveFocus "Up"; }
        bind "Tab" { SwitchFocus; }
        bind ";" { FocusLastPane; }
        bind "n" { NewPane; SwitchToMode "Locked"; }
        bind "a" { NewFloatingPane; SwitchToMode "Locked"; }
        bind "d" { NewPane "Down"; SwitchToMode "Locked"; }
        bind "r" { NewPane "Right"; SwitchToMode "Locked"; }
        bind "s" { NewPane "stacked"; SwitchToMode "Locked"; }
        bind "Shift s" { ToggleStackListOrientation; SwitchToMode "Locked"; }
        bind "x" { CloseFocus; SwitchToMode "Locked"; }
        bind "f" { ToggleFocusFullscreen; SwitchToMode "Locked"; }
        bind "Shift f" { ToggleFocusNoUiFullscreen; SwitchToMode "Locked"; }
        bind "z" { TogglePaneFrames; SwitchToMode "Locked"; }
        bind "Shift z" { ToggleBars; SwitchToMode "Locked"; }
        bind "w" { ToggleFloatingPanes; SwitchToMode "Locked"; }
        bind "e" { TogglePaneEmbedOrFloating; SwitchToMode "Locked"; }
        bind "c" { SwitchToMode "RenamePane"; PaneNameInput 0; }
        bind "i" { TogglePanePinned; SwitchToMode "Locked"; }
        bind "u" { MutePane; SwitchToMode "Locked"; }
        bind "g" { IgnorePaneOutput; SwitchToMode "Locked"; }
        bind "v" { WatchPane; SwitchToMode "Locked"; }
    }
    move {
        bind "m" { SwitchToMode "Normal"; }
        bind "n" "Tab" { MovePane; }
        bind "p" { MovePaneBackwards; }
        bind "h" "Left" { MovePane "Left"; }
        bind "j" "Down" { MovePane "Down"; }
        bind "k" "Up" { MovePane "Up"; }
        bind "l" "Right" { MovePane "Right"; }
    }
    tab {
        bind "t" { SwitchToMode "Normal"; }
        bind "r" { SwitchToMode "RenameTab"; TabNameInput 0; }
        bind "h" "Left" "Up" "k" { GoToPreviousTab; }
        bind "l" "Right" "Down" "j" { GoToNextTab; }
        bind "n" { NewTab; SwitchToMode "Locked"; }
        bind "x" { CloseTab; SwitchToMode "Locked"; }
        bind "s" { ToggleActiveSyncTab; SwitchToMode "Locked"; }
        bind "b" { BreakPane; SwitchToMode "Locked"; }
        bind "]" { BreakPaneRight; SwitchToMode "Locked"; }
        bind "[" { BreakPaneLeft; SwitchToMode "Locked"; }
        bind "1" { GoToTab 1; SwitchToMode "Locked"; }
        bind "2" { GoToTab 2; SwitchToMode "Locked"; }
        bind "3" { GoToTab 3; SwitchToMode "Locked"; }
        bind "4" { GoToTab 4; SwitchToMode "Locked"; }
        bind "5" { GoToTab 5; SwitchToMode "Locked"; }
        bind "6" { GoToTab 6; SwitchToMode "Locked"; }
        bind "7" { GoToTab 7; SwitchToMode "Locked"; }
        bind "8" { GoToTab 8; SwitchToMode "Locked"; }
        bind "9" { GoToTab 9; SwitchToMode "Locked"; }
        bind "Tab" { ToggleTab; }
        bind "Space" { NextSwapLayout; }
        bind "Shift Space" { PreviousSwapLayout; }
        bind "u" { MuteTab; SwitchToMode "Locked"; }
    }
    scroll {
        bind "s" { SwitchToMode "Normal"; }
        bind "e" { EditScrollback; SwitchToMode "Locked"; }
        bind "f" { SwitchToMode "EnterSearch"; SearchInput 0; }
        bind "Ctrl c" { ScrollToBottom; SwitchToMode "Locked"; }
        bind "j" "Down" { ScrollDown; }
        bind "k" "Up" { ScrollUp; }
        bind "Ctrl f" "PageDown" "Right" "l" { PageScrollDown; }
        bind "Ctrl b" "PageUp" "Left" "h" { PageScrollUp; }
        bind "d" { HalfPageScrollDown; }
        bind "u" { HalfPageScrollUp; }
        bind "{secondary} left" { MoveFocusOrTab "left"; SwitchToMode "locked"; }
        bind "{secondary} down" { MoveFocus "down"; SwitchToMode "locked"; }
        bind "{secondary} up" { MoveFocus "up"; SwitchToMode "locked"; }
        bind "{secondary} right" { MoveFocusOrTab "right"; SwitchToMode "locked"; }
        bind "{secondary} h" { MoveFocusOrTab "left"; SwitchToMode "locked"; }
        bind "{secondary} j" { MoveFocus "down"; SwitchToMode "locked"; }
        bind "{secondary} k" { MoveFocus "up"; SwitchToMode "locked"; }
        bind "{secondary} l" { MoveFocusOrTab "right"; SwitchToMode "locked"; }
        bind "[" { ScrollToPreviousPrompt; }
        bind "]" { ScrollToNextPrompt; }
        bind "m" { SelectCommandAtScrollPosition; }
        bind "c" { CopyLastCommandOutput; SwitchToMode "Locked"; }
    }
    search {
        bind "Ctrl c" { ScrollToBottom; SwitchToMode "Locked"; }
        bind "j" "Down" { ScrollDown; }
        bind "k" "Up" { ScrollUp; }
        bind "Ctrl f" "PageDown" "Right" "l" { PageScrollDown; }
        bind "Ctrl b" "PageUp" "Left" "h" { PageScrollUp; }
        bind "d" { HalfPageScrollDown; }
        bind "u" { HalfPageScrollUp; }
        bind "n" { Search "down"; }
        bind "p" { Search "up"; }
        bind "c" { SearchToggleOption "CaseSensitivity"; }
        bind "w" { SearchToggleOption "Wrap"; }
        bind "o" { SearchToggleOption "WholeWord"; }
        bind "[" { ScrollToPreviousPrompt; }
        bind "]" { ScrollToNextPrompt; }
        bind "m" { SelectCommandAtScrollPosition; }
    }
    entersearch {
        bind "Ctrl c" "Esc" { SwitchToMode "Scroll"; }
        bind "Enter" { SwitchToMode "Search"; }
    }
    renametab {
        bind "Ctrl c" "Enter" { SwitchToMode "Locked"; }
        bind "Esc" { UndoRenameTab; SwitchToMode "Tab"; }
    }
    renamepane {
        bind "Ctrl c" "Enter" { SwitchToMode "Locked"; }
        bind "Esc" { UndoRenamePane; SwitchToMode "Pane"; }
    }
    renamesession {
        bind "Ctrl c" "Enter" { SwitchToMode "Locked"; }
        bind "Esc" { UndoRenameSession; SwitchToMode "Session"; }
    }
    session {
        bind "o" { SwitchToMode "Normal"; }
        bind "d" { Detach; }
        bind "i" { ToggleSessionCard; SwitchToMode "Locked"; }
        bind "r" { SwitchToMode "RenameSession"; SessionNameInput 0; }
        bind "]" { FocusHostSession; SwitchToMode "Locked"; }
        bind "[" { FocusGuestSession; SwitchToMode "Locked"; }
        bind "f" { ToggleHostFullscreen; SwitchToMode "Locked"; }
        bind "u" { MuteSession; SwitchToMode "Locked"; }
        bind "Tab" { ToggleSession; SwitchToMode "Locked"; }
        bind "Left" { GoToPreviousSession; SwitchToMode "Locked"; }
        bind "Right" { GoToNextSession; SwitchToMode "Locked"; }
        bind "n" { GoToNextAttention; SwitchToMode "Locked"; }
        bind "w" { LaunchOrFocusPlugin "session-manager"; SwitchToMode "Locked"; }
        bind "c" { LaunchOrFocusPlugin "configuration"; SwitchToMode "Locked"; }
        bind "p" { LaunchOrFocusPlugin "plugin-manager"; SwitchToMode "Locked"; }
        bind "a" { LaunchOrFocusPlugin "zellij:about"; SwitchToMode "Locked"; }
        bind "s" { LaunchOrFocusPlugin "zellij:share"; SwitchToMode "Locked"; }
        bind "l" { LaunchOrFocusPlugin "zellij:layout-manager"; SwitchToMode "Locked"; }
    }
}
"#;
