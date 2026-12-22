import Carbon.HIToolbox

// The other Agenthail app shares keyboardShortcuts; these are its keys this app has no command for.
enum SharedAppShortcuts {
    struct Command {
        let id: String
        let title: String
        let defaultShortcut: StoredShortcut?
    }

    static let commands: [Command] = [
        Command(id: "talk", title: "Talk to orchestrator", defaultShortcut: StoredShortcut(carbonKeyCode: kVK_ANSI_T, carbonModifiers: cmdKey | optionKey)),
        Command(id: "textBigger", title: "Make text bigger", defaultShortcut: StoredShortcut(carbonKeyCode: kVK_ANSI_Equal, carbonModifiers: cmdKey)),
        Command(id: "textSmaller", title: "Make text smaller", defaultShortcut: StoredShortcut(carbonKeyCode: kVK_ANSI_Minus, carbonModifiers: cmdKey)),
        Command(id: "textActual", title: "Actual text size", defaultShortcut: StoredShortcut(carbonKeyCode: kVK_ANSI_0, carbonModifiers: cmdKey)),
        Command(id: "goBack", title: "Back", defaultShortcut: StoredShortcut(carbonKeyCode: kVK_ANSI_LeftBracket, carbonModifiers: cmdKey)),
        Command(id: "goForward", title: "Forward", defaultShortcut: StoredShortcut(carbonKeyCode: kVK_ANSI_RightBracket, carbonModifiers: cmdKey)),
    ]

    static let fixed: [(StoredShortcut, String)] = [
        (StoredShortcut(carbonKeyCode: kVK_ANSI_Comma, carbonModifiers: cmdKey), "Settings"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_S, carbonModifiers: cmdKey | shiftKey), "Chats"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_N, carbonModifiers: cmdKey | shiftKey), "Home"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_D, carbonModifiers: cmdKey | shiftKey), "Decisions for this project"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_J, carbonModifiers: cmdKey), "Next chat that needs you"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_1, carbonModifiers: cmdKey), "Your recent chat 1"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_2, carbonModifiers: cmdKey), "Your recent chat 2"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_3, carbonModifiers: cmdKey), "Your recent chat 3"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_4, carbonModifiers: cmdKey), "Your recent chat 4"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_5, carbonModifiers: cmdKey), "Your recent chat 5"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_1, carbonModifiers: controlKey), "Project shortcut 1"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_2, carbonModifiers: controlKey), "Project shortcut 2"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_3, carbonModifiers: controlKey), "Project shortcut 3"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_4, carbonModifiers: controlKey), "Project shortcut 4"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_5, carbonModifiers: controlKey), "Project shortcut 5"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_6, carbonModifiers: controlKey), "Project shortcut 6"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_7, carbonModifiers: controlKey), "Project shortcut 7"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_8, carbonModifiers: controlKey), "Project shortcut 8"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_9, carbonModifiers: controlKey), "Project shortcut 9"),
        (StoredShortcut(carbonKeyCode: kVK_Tab, carbonModifiers: controlKey), "Next of your recent chats"),
        (StoredShortcut(carbonKeyCode: kVK_Tab, carbonModifiers: controlKey | shiftKey), "Previous of your recent chats"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_Q, carbonModifiers: cmdKey), "Quit Agenthail"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_H, carbonModifiers: cmdKey), "Hide Agenthail"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_M, carbonModifiers: cmdKey), "Minimize"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_C, carbonModifiers: cmdKey), "Copy"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_X, carbonModifiers: cmdKey), "Cut"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_V, carbonModifiers: cmdKey), "Paste"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_A, carbonModifiers: cmdKey), "Select all"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_Z, carbonModifiers: cmdKey), "Undo"),
        (StoredShortcut(carbonKeyCode: kVK_ANSI_Z, carbonModifiers: cmdKey | shiftKey), "Redo"),
    ]

    static let thisAppOnly: Set<AppCommand> = [.showRunning, .showRecent, .showAll, .showArchived, .toggleSidebar, .expandAgentMessages, .send, .sendAlternate, .rename]
}
