//! Every user-invokable command ("script" in NVDA terms).
//!
//! The list mirrors NVDA 2026.3's `globalCommands` plus Speechyaap additions
//! (speech history, AI agent, subtitle reader).

macro_rules! commands {
    ($($variant:ident => $id:literal, $cat:literal, $desc:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Command { $($variant),* }

        impl Command {
            pub const ALL: &'static [Command] = &[$(Command::$variant),*];
            pub fn id(self) -> &'static str { match self { $(Command::$variant => $id),* } }
            pub fn category(self) -> &'static str { match self { $(Command::$variant => $cat),* } }
            pub fn description(self) -> &'static str { match self { $(Command::$variant => $desc),* } }
            pub fn from_id(id: &str) -> Option<Command> {
                match id { $($id => Some(Command::$variant),)* _ => None }
            }
        }
    };
}

commands! {
    // --- System / app
    Quit => "quit", "system", "Quits Speechyaap";
    Restart => "restart", "system", "Restarts Speechyaap";
    ShowMenu => "showGui", "system", "Opens the Speechyaap menu";
    SaveConfig => "saveConfiguration", "system", "Saves the current configuration";
    RevertConfig => "revertConfiguration", "system", "Reloads configuration from disk (press twice for factory defaults)";
    InputHelp => "toggleInputHelp", "input", "Turns input help on or off. When on, keys report their command instead of running it";
    PassNextKey => "passNextKeyThrough", "input", "The next key press is sent straight to the application";
    SleepMode => "toggleSleepMode", "system", "Turns sleep mode on or off for the current application: Speechyaap stays silent and passes every key";
    SpeakCommandKeys => "toggleSpeakCommandKeys", "input", "Toggles speaking of all non-character keys";
    SpeakTypedChars => "toggleSpeakTypedCharacters", "input", "Toggles speaking of typed characters";
    SpeakTypedWords => "toggleSpeakTypedWords", "input", "Toggles speaking of typed words";
    ToggleKeyboardLayout => "toggleKeyboardLayout", "input", "Toggles between desktop and laptop keyboard layout";

    // --- Reporting
    DateTime => "dateTime", "system", "Reports the current time. Press twice for the date";
    Battery => "say_battery_status", "system", "Reports battery status and time remaining";
    Title => "title", "system", "Reports the title of the current application or foreground window. Press twice to spell, three times to copy";
    ReadForeground => "speakForeground", "system", "Reads all controls in the active window";
    CurrentFocus => "reportCurrentFocus", "focus", "Reports the object with focus. Press twice to spell";
    CurrentLine => "reportCurrentLine", "systemCaret", "Reports the current line under the caret. Press twice to spell, three times phonetically";
    CurrentSelection => "reportCurrentSelection", "systemCaret", "Announces the current selection";
    SayAll => "sayAll", "systemCaret", "Reads from the system caret to the end of the text";
    Shortcut => "reportFocusObjectAccelerator", "focus", "Reports the shortcut key of the focused object";
    StatusBar => "reportStatusLine", "focus", "Reads the status bar. Press twice to spell, three times to copy";
    Clipboard => "reportClipboardText", "system", "Reports the text on the clipboard";
    Formatting => "reportFormatting", "systemCaret", "Reports formatting info at the caret";
    LinkDestination => "reportLinkDestination", "tools", "Reports the destination URL of the link under the caret or navigator";
    CaretLocation => "reportCaretLocation", "systemCaret", "Reports the position of the caret";
    AppModuleInfo => "reportAppModuleInfo", "tools", "Reports the current application name";
    DevInfo => "navigatorObject_devInfo", "tools", "Logs developer information about the navigator object";

    // --- Speech
    StopSpeech => "stopSpeech", "speech", "Stops speech";
    PauseSpeech => "pauseSpeech", "speech", "Pauses or resumes speech";
    CycleSpeechMode => "speechMode", "speech", "Cycles speech mode between talk, beeps, on-demand and off";
    AddPronunciation => "addPronunciation", "speech", "Teaches Speechyaap how to say a word: type the word, an equals sign and how to say it. Nothing after the equals sign removes it";
    CycleSymbolLevel => "cycleSpeechSymbolLevel", "speech", "Cycles through punctuation levels: none, some, most, all";
    SynthSettingNext => "nextSynthSetting", "speech", "Moves to the next voice setting in the synth settings ring";
    SynthSettingPrev => "previousSynthSetting", "speech", "Moves to the previous voice setting";
    SynthSettingInc => "increaseSynthSetting", "speech", "Increases the current voice setting";
    SynthSettingDec => "decreaseSynthSetting", "speech", "Decreases the current voice setting";
    SynthSettingIncLarge => "increaseLargeSynthSetting", "speech", "Increases the current voice setting in a larger step";
    SynthSettingDecLarge => "decreaseLargeSynthSetting", "speech", "Decreases the current voice setting in a larger step";
    RepeatLast => "repeatLastSpokenInformation", "speech", "Repeats the last information spoken. Press twice to copy it";
    HistoryPrev => "speechHistoryPrevious", "speech", "Reviews the previous spoken message (speech history)";
    HistoryNext => "speechHistoryNext", "speech", "Reviews the next spoken message (speech history)";
    HistoryCopy => "speechHistoryCopy", "speech", "Copies the last spoken message to the clipboard";
    SpeechViewer => "toggleSpeechViewer", "tools", "Toggles the speech viewer log";

    // --- Object navigation
    NavCurrent => "navigatorObject_current", "objectNavigation", "Reports the current navigator object. Press twice to spell";
    NavParent => "navigatorObject_parent", "objectNavigation", "Moves the navigator object to its parent";
    NavFirstChild => "navigatorObject_firstChild", "objectNavigation", "Moves the navigator object to its first child";
    NavNext => "navigatorObject_next", "objectNavigation", "Moves the navigator object to the next object";
    NavPrev => "navigatorObject_previous", "objectNavigation", "Moves the navigator object to the previous object";
    NavNextInFlow => "navigatorObject_nextInFlow", "objectNavigation", "Moves to the next object in a flattened view of the window: every control in reading order, whether or not it can take focus";
    NavPrevInFlow => "navigatorObject_previousInFlow", "objectNavigation", "Moves to the previous object in a flattened view of the window";
    NavToMouse => "navigatorObject_toMouse", "objectNavigation", "Moves the navigator object to the object under the mouse";
    NavToFocus => "navigatorObject_toFocus", "objectNavigation", "Moves the navigator object to the focus";
    FocusToNav => "navigatorObject_moveFocus", "objectNavigation", "Sets focus to the navigator object";
    Activate => "review_activate", "objectNavigation", "Performs the default action on the navigator object";
    ToggleSimpleReview => "toggleSimpleReviewMode", "objectNavigation", "Toggles simple review mode (hides layout-only objects)";

    // --- Text review cursor
    ReviewTop => "review_top", "textReview", "Moves the review cursor to the top line";
    ReviewBottom => "review_bottom", "textReview", "Moves the review cursor to the bottom line";
    ReviewPrevLine => "review_previousLine", "textReview", "Moves the review cursor to the previous line";
    ReviewCurrentLine => "review_currentLine", "textReview", "Reports the line at the review cursor. Twice to spell";
    ReviewNextLine => "review_nextLine", "textReview", "Moves the review cursor to the next line";
    ReviewPrevWord => "review_previousWord", "textReview", "Moves the review cursor to the previous word";
    ReviewCurrentWord => "review_currentWord", "textReview", "Reports the word at the review cursor. Twice to spell";
    ReviewNextWord => "review_nextWord", "textReview", "Moves the review cursor to the next word";
    ReviewPrevChar => "review_previousCharacter", "textReview", "Moves the review cursor to the previous character";
    ReviewCurrentChar => "review_currentCharacter", "textReview", "Reports the character at the review cursor. Twice for phonetic, three times for code point";
    ReviewNextChar => "review_nextCharacter", "textReview", "Moves the review cursor to the next character";
    ReviewStartOfLine => "review_startOfLine", "textReview", "Moves the review cursor to the start of the line";
    ReviewEndOfLine => "review_endOfLine", "textReview", "Moves the review cursor to the end of the line";
    ReviewSayAll => "review_sayAll", "textReview", "Reads from the review cursor to the end";
    ReviewMarkStart => "review_markStartForCopy", "textReview", "Marks the review position as the start of a copy";
    ReviewCopy => "review_copy", "textReview", "Copies from the start marker to the review cursor";

    // --- Browse mode
    ToggleBrowseMode => "toggleFocusMode", "browseMode", "Toggles between browse mode and focus mode";
    ToggleLetterNavigation => "toggleLetterNavigation", "browseMode", "Toggles single letter navigation so the page can receive its own character shortcuts";
    ActionsMenu => "actionsMenu", "navigation", "Lists the actions of the current object (press, show menu, reply, delete...) and performs the one you choose";
    DockMenu => "dock", "navigation", "Lists the Dock (on Windows: moves to the taskbar); Enter opens the app";
    MenuBar => "menuBar", "navigation", "Opens the application's menus; press twice for the status menus (Wi-Fi, battery, clock)";
    ListItems => "listItems", "navigation", "Lists every item of the current list, scrolling through all of it (all chats, all messages); Enter opens the one you choose";
    VoiceMessage => "voiceMessage", "navigation", "Presses the voice message or record button (WhatsApp, Telegram, Messages)";
    GoToTypingField => "goToTypingField", "navigation", "Goes to the window's main text field (a message box, a document) so you can type";
    LastListItem => "lastListItem", "navigation", "Goes to the last item of the list you are in, or of the window's main list: the newest message in a chat";
    FirstListItem => "firstListItem", "navigation", "Goes to the first item of the list you are in, or of the window's main list";
    ElementsList => "elementsList", "browseMode", "Lists links, headings, form fields, buttons, landmarks, tables and frames";
    Find => "find", "browseMode", "Finds text in the current document or window";
    FindNext => "findNext", "browseMode", "Finds the next occurrence of the last search";
    FindPrev => "findPrevious", "browseMode", "Finds the previous occurrence of the last search";
    NextHeading => "nextHeading", "browseMode", "Next heading"; PrevHeading => "previousHeading", "browseMode", "Previous heading";
    NextHeading1 => "nextHeading1", "browseMode", "Next heading level 1"; PrevHeading1 => "previousHeading1", "browseMode", "Previous heading level 1";
    NextHeading2 => "nextHeading2", "browseMode", "Next heading level 2"; PrevHeading2 => "previousHeading2", "browseMode", "Previous heading level 2";
    NextHeading3 => "nextHeading3", "browseMode", "Next heading level 3"; PrevHeading3 => "previousHeading3", "browseMode", "Previous heading level 3";
    NextHeading4 => "nextHeading4", "browseMode", "Next heading level 4"; PrevHeading4 => "previousHeading4", "browseMode", "Previous heading level 4";
    NextHeading5 => "nextHeading5", "browseMode", "Next heading level 5"; PrevHeading5 => "previousHeading5", "browseMode", "Previous heading level 5";
    NextHeading6 => "nextHeading6", "browseMode", "Next heading level 6"; PrevHeading6 => "previousHeading6", "browseMode", "Previous heading level 6";
    NextLink => "nextLink", "browseMode", "Next link"; PrevLink => "previousLink", "browseMode", "Previous link";
    NextVisitedLink => "nextVisitedLink", "browseMode", "Next visited link"; PrevVisitedLink => "previousVisitedLink", "browseMode", "Previous visited link";
    NextButton => "nextButton", "browseMode", "Next button"; PrevButton => "previousButton", "browseMode", "Previous button";
    NextFormField => "nextFormField", "browseMode", "Next form field"; PrevFormField => "previousFormField", "browseMode", "Previous form field";
    NextEdit => "nextEdit", "browseMode", "Next edit field"; PrevEdit => "previousEdit", "browseMode", "Previous edit field";
    NextCheckBox => "nextCheckBox", "browseMode", "Next check box"; PrevCheckBox => "previousCheckBox", "browseMode", "Previous check box";
    NextRadio => "nextRadioButton", "browseMode", "Next radio button"; PrevRadio => "previousRadioButton", "browseMode", "Previous radio button";
    NextCombo => "nextComboBox", "browseMode", "Next combo box"; PrevCombo => "previousComboBox", "browseMode", "Previous combo box";
    NextList => "nextList", "browseMode", "Next list"; PrevList => "previousList", "browseMode", "Previous list";
    NextListItem => "nextListItem", "browseMode", "Next list item"; PrevListItem => "previousListItem", "browseMode", "Previous list item";
    NextTable => "nextTable", "browseMode", "Next table"; PrevTable => "previousTable", "browseMode", "Previous table";
    NextGraphic => "nextGraphic", "browseMode", "Next graphic"; PrevGraphic => "previousGraphic", "browseMode", "Previous graphic";
    NextLandmark => "nextLandmark", "browseMode", "Next landmark"; PrevLandmark => "previousLandmark", "browseMode", "Previous landmark";
    NextParagraph => "nextParagraph", "browseMode", "Next paragraph"; PrevParagraph => "previousParagraph", "browseMode", "Previous paragraph";
    NextUnvisitedLink => "nextUnvisitedLink", "browseMode", "Next unvisited link"; PrevUnvisitedLink => "previousUnvisitedLink", "browseMode", "Previous unvisited link";
    NextBlockQuote => "nextBlockQuote", "browseMode", "Next block quote"; PrevBlockQuote => "previousBlockQuote", "browseMode", "Previous block quote";
    NextSeparator => "nextSeparator", "browseMode", "Next separator"; PrevSeparator => "previousSeparator", "browseMode", "Previous separator";
    NextFrame => "nextFrame", "browseMode", "Next frame"; PrevFrame => "previousFrame", "browseMode", "Previous frame";
    NextEmbedded => "nextEmbeddedObject", "browseMode", "Next embedded object"; PrevEmbedded => "previousEmbeddedObject", "browseMode", "Previous embedded object";
    NextArticle => "nextArticle", "browseMode", "Next article"; PrevArticle => "previousArticle", "browseMode", "Previous article";
    NextTab => "nextTab", "browseMode", "Next tab"; PrevTab => "previousTab", "browseMode", "Previous tab";
    NextMenuItem => "nextMenuItem", "browseMode", "Next menu item"; PrevMenuItem => "previousMenuItem", "browseMode", "Previous menu item";
    ContainerEnd => "moveToEndOfContainer", "browseMode", "Moves past the end of the current container (list, table)"; ContainerStart => "moveToStartOfContainer", "browseMode", "Moves to the start of the current container";
    TableNextCol => "nextColumn", "browseMode", "Table: next cell in the row"; TablePrevCol => "previousColumn", "browseMode", "Table: previous cell in the row";
    TableNextRow => "nextRow", "browseMode", "Table: cell below"; TablePrevRow => "previousRow", "browseMode", "Table: cell above";
    BrowseNextChar => "browseNextChar", "browseMode", "Next character in browse mode"; BrowsePrevChar => "browsePrevChar", "browseMode", "Previous character in browse mode";
    BrowseNextWord => "browseNextWord", "browseMode", "Next word in browse mode"; BrowsePrevWord => "browsePrevWord", "browseMode", "Previous word in browse mode";
    BrowseLineStart => "browseLineStart", "browseMode", "Start of line in browse mode"; BrowseLineEnd => "browseLineEnd", "browseMode", "End of line in browse mode";
    BrowsePageDown => "browsePageDown", "browseMode", "Moves 20 lines down"; BrowsePageUp => "browsePageUp", "browseMode", "Moves 20 lines up";
    BrowseCopy => "browseCopyLine", "browseMode", "Copies the current browse mode line";
    BrowseRefresh => "refreshBuffer", "browseMode", "Re-reads the page or window so new content appears in browse mode";
    ExitFocusMode => "exitFocusMode", "browseMode", "Returns from focus mode to browse mode in a document";
    NextNotLink => "nextNotLinkBlock", "browseMode", "Skips past blocks of links to the next text"; PrevNotLink => "previousNotLinkBlock", "browseMode", "Previous text after links";
    BrowseNextLine => "browseNextLine", "browseMode", "Next line in browse mode"; BrowsePrevLine => "browsePrevLine", "browseMode", "Previous line in browse mode";
    BrowseTop => "browseTop", "browseMode", "Top of document"; BrowseBottom => "browseBottom", "browseMode", "Bottom of document";
    ExploreNextControl => "exploreNextControl", "browseMode", "Explore mode: moves to the next control (button, field, link, list item), as Tab would";
    ExplorePrevControl => "explorePreviousControl", "browseMode", "Explore mode: moves to the previous control";
    BrowseActivate => "browseActivate", "browseMode", "Activates the current element in browse mode";

    // --- Files (any file manager: Finder, File Explorer, Files, Dolphin...)
    FileOpen => "fileOpen", "files", "Opens the selected file or folder";
    FileParent => "fileParent", "files", "Goes up to the parent folder";
    FileTrash => "fileTrash", "files", "Moves the selected items to the trash";
    FileCopy => "fileCopy", "files", "Copies the selected files";
    FileCut => "fileCut", "files", "Cuts the selected files, to move them with paste";
    FilePaste => "filePaste", "files", "Pastes copied or cut files into this folder";
    FileSelectAll => "fileSelectAll", "files", "Selects every item in the folder";
    FileRename => "fileRename", "files", "Renames the selected item";
    FileNewFolder => "fileNewFolder", "files", "Creates a new folder here";
    FileNewFile => "fileNewFile", "files", "Creates a new empty text file here";
    FileCopyPath => "fileCopyPath", "files", "Copies the full path of the selected items";
    FileProperties => "fileProperties", "files", "Shows information about the selected item";
    FileGoTo => "fileGoTo", "files", "Goes to a folder by typing its location";
    FocusFileList => "focusFileList", "files", "Moves keyboard focus to the files in the current file manager window";
    FileWhere => "fileWhere", "files", "Reports the current folder and how many items it has";

    // --- Mouse
    MouseLeftClick => "leftMouseClick", "mouse", "Clicks the left mouse button at the navigator object";
    MouseRightClick => "rightMouseClick", "mouse", "Clicks the right mouse button at the navigator object";
    MoveMouseToNav => "moveMouseToNavigatorObject", "mouse", "Moves the mouse to the navigator object";
    ToggleMouseTracking => "toggleMouseTracking", "mouse", "Toggles reporting of objects under the mouse";

    // --- Vision / privacy
    ScreenCurtain => "toggleScreenCurtain", "vision", "Toggles the screen curtain (blacks out the screen for privacy)";
    ScreenCurtainState => "reportScreenCurtainState", "vision", "Reports whether the screen curtain is on";
    OcrNavigator => "recognizeWithOcr", "vision", "Recognizes the text of the navigator object or window with on-device OCR";

    // --- Mouse (continued)
    MouseLeftLock => "toggleLeftMouseButton", "mouse", "Locks the left mouse button down; press again to release it (drag and drop)";
    MouseRightLock => "toggleRightMouseButton", "mouse", "Locks the right mouse button down; press again to release it";
    ScrollUp => "mouseScrollUp", "mouse", "Scrolls up at the mouse position";
    ScrollDown => "mouseScrollDown", "mouse", "Scrolls down at the mouse position";
    ScrollLeft => "mouseScrollLeft", "mouse", "Scrolls left at the mouse position";
    ScrollRight => "mouseScrollRight", "mouse", "Scrolls right at the mouse position";

    // --- Text: sentences and tables under the system caret / focus
    NextSentence => "nextSentence", "systemCaret", "Moves the caret to the next sentence and reads it";
    PrevSentence => "previousSentence", "systemCaret", "Moves the caret to the previous sentence and reads it";
    CellLeft => "table_previousColumn", "table", "Moves to the previous column in the same row";
    CellRight => "table_nextColumn", "table", "Moves to the next column in the same row";
    CellUp => "table_previousRow", "table", "Moves to the previous row in the same column";
    CellDown => "table_nextRow", "table", "Moves to the next row in the same column";
    CellFirstCol => "table_firstColumn", "table", "Moves to the first column in the row";
    CellLastCol => "table_lastColumn", "table", "Moves to the last column in the row";
    CellFirstRow => "table_firstRow", "table", "Moves to the first row in the column";
    CellLastRow => "table_lastRow", "table", "Moves to the last row in the column";
    SayAllRow => "table_sayAllRow", "table", "Reads the row from the current cell to the end";
    SayAllColumn => "table_sayAllColumn", "table", "Reads the column from the current cell to the bottom";
    ReadRow => "table_readRow", "table", "Reads the whole current row";
    ReadColumn => "table_readColumn", "table", "Reads the whole current column";
    SetColumnHeaders => "setColumnHeader", "table", "Marks this row as the column headers (press twice to clear)";
    SetRowHeaders => "setRowHeader", "table", "Marks this column as the row headers (press twice to clear)";

    // --- Application helpers (terminals, editors, browsers, chat, Office)
    RecentMessage1 => "recentMessage1", "apps", "Reads the most recent message or notification";
    RecentMessage2 => "recentMessage2", "apps", "Reads the 2nd most recent message";
    RecentMessage3 => "recentMessage3", "apps", "Reads the 3rd most recent message";
    RecentMessage4 => "recentMessage4", "apps", "Reads the 4th most recent message";
    RecentMessage5 => "recentMessage5", "apps", "Reads the 5th most recent message";
    RecentMessage6 => "recentMessage6", "apps", "Reads the 6th most recent message";
    RecentMessage7 => "recentMessage7", "apps", "Reads the 7th most recent message";
    RecentMessage8 => "recentMessage8", "apps", "Reads the 8th most recent message";
    RecentMessage9 => "recentMessage9", "apps", "Reads the 9th most recent message";
    AppStatusLine => "appStatusLine", "apps", "Terminals and nano: reads the status line (nano's message line, or the last line of output)";
    AppHelpLines => "appHelpLines", "apps", "Terminals and nano: reads the shortcut help lines at the bottom of the screen";
    AppAddress => "appAddress", "apps", "Browsers: reads the address of the current page. Press twice to copy it";
    AppTabs => "appTabs", "apps", "Browsers and editors: lists the open tabs and moves to the one you choose";
    AppDocStats => "appDocumentStats", "apps", "Editors: reports the line, total lines, words and characters of the document";
    AppNotes => "appSpeakerNotes", "apps", "PowerPoint and Keynote: reads the speaker notes of the current slide";
    AppComment => "appComment", "apps", "Word and Excel: reads the comment or note on the current cell or text";
    AppFormula => "appFormula", "apps", "Spreadsheets: reads the formula of the current cell";
    AppKeysHelp => "appKeysHelp", "apps", "Says which application commands work in the current application";
    ToggleTerminalEcho => "toggleTerminalOutput", "apps", "Toggles reading of new output in terminals and chat windows";

    // --- Magnifier
    MagnifierToggle => "magnifier_toggle", "magnifier", "Turns the magnifier on or off";
    MagnifierZoomIn => "magnifier_zoomIn", "magnifier", "Increases the magnification level";
    MagnifierZoomOut => "magnifier_zoomOut", "magnifier", "Decreases the magnification level";
    MagnifierFilter => "magnifier_colorFilter", "magnifier", "Cycles color filters: normal, grayscale, inverted";
    MagnifierTracking => "magnifier_tracking", "magnifier", "Cycles tracking: follow focus centered, or relative";
    MagnifierOverview => "magnifier_overview", "magnifier", "Shows the entire screen for a moment";
    MagnifierPanLeft => "magnifier_panLeft", "magnifier", "Pans the magnified view left";
    MagnifierPanRight => "magnifier_panRight", "magnifier", "Pans the magnified view right";
    MagnifierPanUp => "magnifier_panUp", "magnifier", "Pans the magnified view up";
    MagnifierPanDown => "magnifier_panDown", "magnifier", "Pans the magnified view down";
    MagnifierEdgeLeft => "magnifier_edgeLeft", "magnifier", "Pans to the left edge of the screen";
    MagnifierEdgeRight => "magnifier_edgeRight", "magnifier", "Pans to the right edge of the screen";
    MagnifierEdgeTop => "magnifier_edgeTop", "magnifier", "Pans to the top edge of the screen";
    MagnifierEdgeBottom => "magnifier_edgeBottom", "magnifier", "Pans to the bottom edge of the screen";
    MagnifierMouseToView => "magnifier_mouseToView", "magnifier", "Moves the mouse to the center of the magnified view";

    // --- Audio
    SoundSplit => "cycleSoundSplit", "audio", "Cycles sound split: Speechyaap in the left ear, the right ear, or both";
    AudioDucking => "cycleAudioDuckingMode", "audio", "Cycles audio ducking: lower other apps while Speechyaap speaks, always, or never";

    // --- Math
    MathInteract => "interactWithMath", "math", "Reads the math expression at the navigator object, and lets you explore it with the arrow keys";

    // --- Braille (continued)
    BrailleNextLine => "braille_nextLine", "braille", "Moves the braille display to the next line";
    BraillePrevLine => "braille_previousLine", "braille", "Moves the braille display to the previous line";
    BrailleToFocus => "braille_toFocus", "braille", "Moves the braille display to the focus";
    BrailleMode => "braille_toggleMode", "braille", "Cycles braille mode: follow cursors, or show speech output";
    BrailleCursor => "braille_toggleCursor", "braille", "Turns the braille cursor on or off";
    BrailleGrade => "braille_cycleTable", "braille", "Cycles the braille table: computer braille, grade 1, grade 2";

    // --- Add-ons
    AddonsReload => "addons_reload", "addons", "Reloads add-ons from the add-ons folder";
    AddonsList => "addons_list", "addons", "Lists installed add-ons and their keys";

    // --- Braille
    BrailleScrollBack => "braille_scrollBack", "braille", "Scrolls the braille display back";
    BrailleScrollForward => "braille_scrollForward", "braille", "Scrolls the braille display forward";
    BrailleToggleTether => "braille_toggleTether", "braille", "Toggles braille tethering between focus and review";

    // --- Speechyaap AI agent (inaccessible apps, games, video)
    AgentDescribe => "agentDescribe", "agent", "AI agent: describes the active window and lists the controls it finds";
    AgentNextElement => "agentNextElement", "agent", "AI agent: moves to the next detected element";
    AgentPrevElement => "agentPrevElement", "agent", "AI agent: moves to the previous detected element";
    AgentActivateElement => "agentActivateElement", "agent", "AI agent: clicks the current detected element";
    AgentGoal => "agentGoal", "agent", "AI agent: asks for a goal and lets the agent carry it out step by step";
    AgentStop => "agentStop", "agent", "AI agent: stops the running agent task";
    SubtitlesToggle => "subtitlesToggle", "agent", "Toggles live subtitle / on-screen text reading for the active window";
    SubtitlesRegion => "subtitlesRegion", "agent", "Sets the subtitle region to the bottom third, bottom quarter, or full window";
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ids_are_unique_and_roundtrip() {
        let mut seen = std::collections::HashSet::new();
        for c in Command::ALL {
            assert!(seen.insert(c.id()), "duplicate id {}", c.id());
            assert_eq!(Command::from_id(c.id()), Some(*c));
            assert!(!c.description().is_empty());
        }
        assert!(Command::ALL.len() > 100);
    }
}
