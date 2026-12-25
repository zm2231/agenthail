// What a plugin can use. Nothing else in the app is reachable from one.

declare module "@agenthail/api" {
    export interface Chat {
        id: string;
        title: string;
        /** The agent it runs: "claude", "codex", "pi"… */
        agent: string;
        project: string | null;
        /** What it's doing: "waiting" means it needs a person. */
        state: "working" | "waiting" | "idle";
        /** What it needs, when it's waiting. */
        needs: string | null;
        /** ISO 8601. */
        lastActive: string;
    }

    export interface Project {
        key: string;
        name: string;
    }

    /** What's true now. Read it while drawing: the page is drawn again whenever it changes. */
    export const app: {
        readonly chats: readonly Chat[];
        readonly projects: readonly Project[];
    };

    /** Opens a page by its address, as in its link: `session/<id>`, `project/<key>/work`, `chats`, `plugin/<name>`. Only works straight from a press or a command, not later or by itself. */
    export function open(address: string): void;

    /**
     * Sends a message to a chat, by its id. Needs `"can": ["send"]` in plugin.json, and only works straight from a press, a
     * command or an input's onSubmit; anywhere else it throws. From onSubmit, the box empties only once the message has been
     * handed over.
     */
    export function send(chat: string, words: string): void;

    /** What's typed in this page's input with that name. Read it while drawing: the page is drawn again as a person types. */
    export function typed(name: string): string;

    /** Runs one of the app's commands by its id, such as `newSession`. Only works straight from a press or a command. */
    export function run(command: string): void;
}
