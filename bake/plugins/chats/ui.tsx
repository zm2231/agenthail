// Chats, as a plugin. It draws the page the app draws by itself without it, from nothing but @agenthail/api.
import { chats, open, scaled, type ChatGroup, type ChatList, type Choice } from "@agenthail/api";

type Branch = ChatGroup["branches"][number];
type Line =
    | { kind: "head"; key: string; group: ChatGroup; first: boolean }
    | { kind: "branch"; key: string; branch: Branch }
    | { kind: "chat"; key: string; id: string; depth: number }
    | { kind: "more"; key: string; group: ChatGroup };

// Every line of the list, one under another, so only those near are drawn. Kept until the list changes.
let laid: { version: string; lines: Line[] } = { version: "", lines: [] };

function lines(list: ChatList): Line[] {
    if (laid.version === list.version) return laid.lines;
    const all: Line[] = [];
    for (const group of list.groups) {
        all.push({ kind: "head", key: `group-head-${group.key}`, group, first: all.length === 0 });
        for (const branch of group.branches) {
            if (branch.label !== null) all.push({ kind: "branch", key: `checkout-${group.key}-${branch.id}`, branch });
            for (const { id, depth } of branch.rows) all.push({ kind: "chat", key: `chat-${id}`, id, depth });
        }
        if (group.unfolded || group.hidden > 0) all.push({ kind: "more", key: `more-${group.key}`, group });
    }
    laid = { version: list.version, lines: all };
    return all;
}

function Head({ group, first }: { group: ChatGroup; first: boolean }) {
    const { name, chats: n, needs, working, computers, open: page } = group;
    const facts = [n === 1 ? "1 chat" : `${n} chats`];
    if (working > 0) facts.push(`${working} working`);
    if (computers.length > 0) facts.push(`on ${computers.join(", ")}`);
    const press = page === null ? {} : { hover: "hover", help: "Open project", onPress: () => open(page) };
    return (
        <row w="full" pt={first ? 0 : 24}>
            <row key={`group-head-${group.key}`} w="full" h={scaled(30)} gap={8} align="center" px={8} radius={6} {...press}>
                <avatar name={name} />
                <text type="strong" color="ink" truncate shrink>{name}</text>
                {needs > 0 ? <text size={11} weight={500} lineHeight={scaled(14)} color="you" help={needs === 1 ? "1 needs you" : `${needs} need you`}>{`${needs}`}</text> : null}
                <spacer />
                <text type="meta" color="ink3">{facts.join(" · ")}</text>
            </row>
        </row>
    );
}

function BranchLine({ branch }: { branch: Branch }) {
    return (
        <row gap={4} align="center" pl={8} pt={10} pb={2}>
            <icon name="branch" size={11} />
            <text type="meta" mono color="ink3" truncate shrink>{branch.label ?? ""}</text>
            {branch.dirty ? <box w={5} h={5} radius={2.5} fill="ink3" label="Uncommitted changes" /> : null}
            {branch.computer !== null ? <text type="meta" color="ink3">{`on ${branch.computer}`}</text> : null}
        </row>
    );
}

function More({ group }: { group: ChatGroup }) {
    const label = group.unfolded ? "Show less" : `Show ${group.hidden} more`;
    return (
        <row w="full" pt={2}>
            <row
                key={`more-${group.key}`} w="full" h={scaled(30)} align="center" pl={16 + scaled(14)} pr={8} radius={6} hover="hover"
                role="button" label={label} focusable onPress={() => chats.unfold(group.key, !group.unfolded)}
            >
                <text type="meta" color="ink2">{label}</text>
            </row>
        </row>
    );
}

function draw(line: Line) {
    switch (line.kind) {
        case "head": return <Head group={line.group} first={line.first} />;
        case "branch": return <BranchLine branch={line.branch} />;
        case "chat": return <row w="full" pt={2}><chat id={line.id} depth={line.depth} /></row>;
        case "more": return <More group={line.group} />;
    }
}

// A menu whose first choice is all of them.
function Filter({ name, label, all, of, value, pick }: { name: string; label: string; all: string; of: readonly Choice[]; value: string | null; pick: (value: string | null) => void }) {
    const known = of.some((x) => x.value === value);
    return <select name={name} label={label} options={[{ value: "", label: all }, ...of]} value={known ? value : ""} onChoose={(e) => pick(e.value || null)} />;
}

function Bar({ list }: { list: ChatList }) {
    const { query, scopes, statuses, agents, projects } = list;
    const scope = scopes.map(({ value, label, count }) => ({ value, label: count === null ? label : `${label} ${count}` }));
    return (
        <col w="full" gap={16}>
            <row w="full" gap={12} align="center">
                <text type="page" color="ink">Chats</text>
                <spacer />
                <input name="search" searches="chats" icon="search" placeholder="Search chats" w={240} shrink minW={120} px={8} py={4} />
            </row>
            <row w="full" gap={8} align="center" wrap>
                <segments name="scope" label="Show" options={scope} value={query.scope} onChoose={(e) => chats.narrow({ scope: e.value })} />
                <spacer />
                <Filter name="status" label="Status" all="All statuses" of={statuses} value={query.status} pick={(status) => chats.narrow({ status })} />
                <Filter name="agent" label="Agent" all="All agents" of={agents} value={query.agent} pick={(agent) => chats.narrow({ agent })} />
                {query.status !== null || query.agent !== null ? <button label="Clear filters" plain small onPress={() => chats.narrow({ status: null, agent: null })} /> : null}
                <Filter name="project" label="Project" all="All projects" of={projects} value={query.project} pick={(project) => chats.narrow({ project })} />
            </row>
        </col>
    );
}

function Footer({ list }: { list: ChatList }) {
    if (list.problem !== null) {
        return (
            <row w="full" gap={10} align="center">
                <text type="meta" color="fail" wrap shrink>{list.problem}</text>
                <row key="sessions-retry"><button label="Try again" plain small onPress={() => chats.load("again")} /></row>
            </row>
        );
    }
    if (list.loadingMore) return <text type="meta" color="ink3">Loading…</text>;
    return list.more ? <row key="sessions-more" w="full"><button label="Show more" plain small grow={1} onPress={() => chats.load("more")} /></row> : null;
}

// A list holds still the first line in view by its key. The very first always has the same one, so what comes in above it at
// the top of the page is seen rather than scrolled past.
export function render() {
    const list = chats.list();
    const all = lines(list);
    return (
        <col w="full" align="center">
            <col w="full" maxW={880} gap={24} px={32} pt={24} pb={32}>
                <Bar list={list} />
                {list.nothing !== "" ? <text type="body" color="ink2" pt={8}>{list.nothing}</text> : null}
                {all.length > 0 ? (
                    <virtualList
                        key="chats" w="full" scrollY={false} count={all.length} estimatedRowHeight={scaled(46)} version={list.version}
                        rowKey={(i) => (i === 0 ? "top" : all[i].key)} renderRow={(i) => draw(all[i])}
                    />
                ) : null}
                <Footer list={list} />
            </col>
        </col>
    );
}
