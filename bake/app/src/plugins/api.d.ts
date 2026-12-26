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

    /** A moment, with how long ago it was: "now", "5m", "3h" or "2d". */
    export interface When {
        at: string;
        ago: string;
        hours: number;
    }

    export interface Project {
        key: string;
        name: string;
        /** How many things need the person. */
        needs: number;
        working: number;
        active: When | null;
        shipped: When | null;
        /** Up to two things that happened since the person last looked at it, and the address of each. */
        recent: readonly { said: string; open: string }[];
    }

    /** Something that waits on the person. `<need id={need.id} />` draws the app's own card for it, with its answers. */
    export interface Need {
        id: string;
        title: string;
        who: string;
        project: string;
        since: string;
        ago: string;
    }

    /** One of the `options` of a `<select>` or `<segments>`: what it's known by, and what it says. */
    export interface Choice {
        value: string;
        label: string;
    }

    /** What the Chats page's list is narrowed to. */
    export interface ChatQuery {
        /** What the search box holds now. What was last read may be for fewer letters. */
        search: string;
        scope: "running" | "current" | "all" | "archived";
        status: string | null;
        agent: string | null;
        /** A project's key. */
        project: string | null;
    }

    /** A project's chats in the list. */
    export interface ChatGroup {
        key: string;
        name: string;
        /** How many chats it has, how many of those read need the person, and how many are working. */
        chats: number;
        needs: number;
        working: number;
        /** Where its chats are, if any is on another computer. */
        computers: readonly string[];
        /** The address of the project's page, if it has one. */
        open: string | null;
        /** How many aren't shown, a chat and the ones it started counting as one. Known before they're read. */
        hidden: number;
        /** Whether all of it is asked for, so there may be less to show. Those not read yet come in by themselves. */
        unfolded: boolean;
        branches: readonly {
            id: string;
            /** Null when the project's branches needn't be told apart. */
            label: string | null;
            computer: string | null;
            /** Whether it has uncommitted changes. */
            dirty: boolean;
            /** For `<chat id={row.id} depth={row.depth} />`. */
            rows: readonly { id: string; depth: number }[];
        }[];
    }

    export interface ChatList {
        query: ChatQuery;
        /** What it can be narrowed to, and how many chats each scope has once that's known. */
        scopes: readonly (Choice & { count: number | null })[];
        statuses: readonly Choice[];
        agents: readonly Choice[];
        projects: readonly Choice[];
        groups: readonly ChatGroup[];
        /** What to say when there are no groups: that it's loading, or that nothing matches. */
        nothing: string;
        /** Why it couldn't be read. */
        problem: string | null;
        loadingMore: boolean;
        /** Whether there's another page to read. */
        more: boolean;
        /** Changes when anything here does, for a `virtualList`'s `version`. */
        version: string;
    }

    /**
     * The Chats page's list, each pane's own. The app reads it and keeps it up to date. Only for a page that draws Chats instead
     * of the app: anywhere else these throw. All but `list` work only straight from a press, a choice or a command.
     */
    export const chats: {
        /** The list as last read. Read it while drawing. */
        list(): ChatList;
        /** Changes what's shown. What's left out stays as it is, and null is any. */
        narrow(change: Partial<ChatQuery>): void;
        /** Shows all of a project's chats, by its group's key, or only the first few. After `narrow`, that's in the new list. */
        unfold(project: string, all: boolean): void;
        /** Reads the next page, or tries again. "more" can't go with `narrow` in the same press. */
        load(what: "more" | "again"): void;
    };

    /** What's true now. Read it while drawing: the page is drawn again whenever it changes. */
    export const app: {
        readonly chats: readonly Chat[];
        readonly projects: readonly Project[];
        /** Whether the projects have been read yet. */
        readonly listed: boolean;
        /** How many chats are working, and whether that's how it is now rather than when last seen. */
        readonly working: number;
        readonly current: boolean;
        readonly needs: {
            readonly state: "looking" | "known" | "failed";
            /** Most pressing first. */
            readonly list: readonly Need[];
            /** What to say when the list is empty. */
            readonly nothing: string;
            /** What other computers said, and what's wrong with this one's answer. */
            readonly notes: readonly string[];
            readonly problem: string | null;
        };
    };

    /** Opens a page by its address, as in its link: `session/<id>`, `project/<key>/work`, `chats`, `plugin/<name>`. `tab` opens it in a tab of its own. Only works straight from a press or a command, not later or by itself. */
    export function open(address: string, how?: { tab?: boolean }): void;

    /**
     * Sends a message to a chat, by its id. Needs `"can": ["send"]` in plugin.json, and only works straight from a press, a
     * command or an input's onSubmit; anywhere else it throws. From onSubmit, the box empties only once the message has been
     * handed over.
     */
    export function send(chat: string, words: string): void;

    /** What's typed in this page's input with that name. Read it while drawing: the page is drawn again as a person types. */
    export function typed(name: string): string;

    /** How tall `<measured name="…">` was when last laid out, or the page itself without a name. */
    export function height(name: string): number | undefined;
    export function height(): number;

    /** Scrolls this page to the element with that `key`. Only works straight from a press or a command. */
    export function show(key: string): void;

    /** Points at the text size the person chose. Any `size` is scaled already. */
    export function scaled(points: number): number;

    /** Runs one of the app's commands by its id, such as `newSession`. Only works straight from a press or a command. */
    export function run(command: string): void;
}
