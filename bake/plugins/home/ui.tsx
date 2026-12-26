// Home, as a plugin. It draws the page the app draws by itself without it, from nothing but @agenthail/api.
import { app, height, open, run, scaled, show, type Project } from "@agenthail/api";

const SHOWN = 3;
const WEEK = 24 * 7;

let allNeeds = false;
let quietOpen = false;

const count = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

const since = (what: string, ago: string) => (ago === "" ? what : ago === "now" ? `${what} now` : `${what} ${ago} ago`);

function TextButton({ id, label, onPress }: { id: string; label: string; onPress: () => void }) {
    return (
        <row key={id} align="center" px={4} py={2} radius={6} hover="hover" role="button" label={label} onPress={onPress}>
            <text type="meta" color="ink2">{label}</text>
        </row>
    );
}

function Dots({ parts }: { parts: any[] }) {
    return parts.flatMap((part, i) => (i > 0 ? [<text type="meta" color="ink3">·</text>, part] : [part]));
}

function Count({ id, said, color, onPress }: { id: string; said: string; color: string; onPress: () => void }) {
    return <row key={id} radius={999} hover="hover" onPress={onPress}><text type="meta" color={color}>{said}</text></row>;
}

function Header({ projects }: { projects: number }) {
    const { state, list } = app.needs;
    const parts = [];
    if (state !== "known") {
        parts.push(<text type="meta" color="ink2">{state === "failed" ? "Couldn't read what needs you" : "Looking for what needs you"}</text>);
    } else if (list.length > 0) {
        parts.push(<Count id="home-count-needs" color="you" said={`${list.length} ${list.length === 1 ? "needs" : "need"} you`} onPress={() => show("home-your-move")} />);
    }
    if (app.current) {
        parts.push(<Count id="home-count-working" color="ink2" said={`${app.working} working`} onPress={() => run("showWorking")} />);
    }
    if (app.listed) {
        parts.push(<Count id="home-count-projects" color="ink2" said={`across ${count(projects, "project", "projects")}`} onPress={() => show("home-projects")} />);
    }
    return (
        <measured name="header">
            <col key="home-header" w="full" gap={4}>
                <text type="page" color="ink">Home</text>
                <row gap={4} align="center" wrap><Dots parts={parts} /></row>
            </col>
        </measured>
    );
}

// How many cards leave the Projects heading in view. All of them until they've been measured.
function fitting() {
    const list = app.needs.list;
    const cap = Math.min(list.length, SHOWN);
    const [header, head] = [height("header"), height("needs-head")];
    if (header === undefined || head === undefined) return cap;
    let bottom = 24 + header + 32 + head + 12;
    for (let i = 0; i < cap; i++) {
        const card = height(`card-${list[i].id}`);
        if (card === undefined) return cap;
        bottom += (i > 0 ? 12 : 0) + card;
        const more = list.length > i + 1 ? 12 + (height("more") ?? 0) : 0;
        if (i > 0 && bottom + more + 32 + (height("projects-head") ?? 0) > height()) return i;
    }
    return cap;
}

const Bar = ({ w, h, fill }: { w: number; h: number; fill: string }) => <box w={w} h={scaled(h)} radius={999} fill={fill} />;

function CardToCome() {
    return (
        <col w="full" maxW={760} gap={10} pad={16} radius={10} fill="raised">
            <Bar w={180} h={10} fill="selected" /><Bar w={420} h={14} fill="selected" /><Bar w={260} h={10} fill="selected" />
        </col>
    );
}

function Problem() {
    return (
        <row w="full" maxW={760} gap={12} align="center">
            <text type="body" color="fail" grow={1} minW={0} wrap>{app.needs.problem ?? ""}</text>
            <button label="Retry" onPress={() => run("refresh")} />
        </row>
    );
}

function YourMove() {
    const { state, list, nothing, notes } = app.needs;
    const said = notes.map((note) => <text type="meta" color="ink2" w="full" wrap>{note}</text>);
    if (list.length === 0) {
        const heading = <text type="title" color="ink">Your move</text>;
        if (state === "looking") return <col w="full" gap={12}>{heading}<CardToCome /><CardToCome /></col>;
        if (state === "failed") return <col w="full" gap={12}>{heading}<Problem />{said}</col>;
        const working = app.working ? ` ${count(app.working, "agent is", "agents are")} working.` : "";
        return <col w="full" gap={12}><text key="home-nothing" type="body" color="ink2">{nothing + working}</text>{said}</col>;
    }
    const fit = fitting();
    const shown = allNeeds ? list : list.slice(0, fit);
    const more = allNeeds ? "Show fewer" : `Show ${list.length - fit} more`;
    return (
        <col key="home-your-move" w="full" gap={12}>
            <measured name="needs-head">
                <col w="full" gap={12}>
                    <row w="full" gap={8} align="center">
                        <text type="title" color="ink">Your move</text>
                        {state === "known" ? <text type="meta" color="you">{`${list.length}`}</text> : null}
                    </row>
                    {state === "failed" ? <Problem /> : null}
                    {said}
                </col>
            </measured>
            {shown.map((need) => <measured name={`card-${need.id}`}><need id={need.id} /></measured>)}
            {list.length > fit ? (
                <measured name="more"><TextButton id="home-more-moves" label={more} onPress={() => { allNeeds = !allNeeds; }} /></measured>
            ) : null}
        </col>
    );
}

function status(p: Project) {
    const parts = [];
    if (p.needs > 0) parts.push(<text type="meta" color="you">{`${p.needs} ${p.needs === 1 ? "needs" : "need"} you`}</text>);
    if (p.working > 0) parts.push(<text type="meta" color="ink3">{`${p.working} working`}</text>);
    if (p.shipped && p.shipped.hours < WEEK) parts.push(<text type="meta" color="ink3">{since("shipped", p.shipped.ago)}</text>);
    else if (parts.length === 0 && p.active) parts.push(<text type="meta" color="ink3">{since("active", p.active.ago)}</text>);
    return parts;
}

function ProjectRow({ p }: { p: Project }) {
    const page = `project/${encodeURIComponent(p.key)}`;
    const links = p.recent.map((line, i) => (
        <text key={`home-digest-${p.key}-${i}`} type="meta" color="ink2" truncate shrink minW={0} px={2} radius={6} hover="hover" onPress={() => open(line.open)}>
            {line.said}
        </text>
    ));
    return (
        <row
            key={`home-project-${p.key}`} w="full" minH={scaled(52)} gap={12} px={8} py={8} radius={6} align="center" hover="hover"
            onPress={(e) => open(page, { tab: e.mod })} onMiddlePress={() => open(page, { tab: true })}
        >
            <avatar name={p.name} />
            <col grow={1} shrink minW={0} gap={2}>
                <row w="full" gap={8} align="center">
                    <text type="strong" color="ink" truncate>{p.name}</text>
                    <row gap={4} align="center"><Dots parts={status(p)} /></row>
                </row>
                {links.length > 0 ? <row w="full" gap={2} align="center" minW={0}><Dots parts={links} /></row> : null}
            </col>
            <icon name="chevron-right" />
        </row>
    );
}

function Projects({ active, quiet }: { active: Project[]; quiet: Project[] }) {
    const heading = <measured name="projects-head"><row pb={8}><text type="title" color="ink">Projects</text></row></measured>;
    if (!app.listed) {
        const rows = [0.6, 0.45, 0.55, 0.4].map((part) => <row w="full" py={12}><Bar w={part * 420} h={12} fill="raised" /></row>);
        return <col key="home-projects" w="full" gap={4}>{heading}<col w="full">{rows}</col></col>;
    }
    if (active.length + quiet.length === 0) {
        return (
            <col key="home-projects" w="full" gap={4}>
                {heading}
                <col w="full" gap={12} align="start">
                    <text type="body" color="ink2">Add a project to start</text>
                    <row key="home-add-project"><button label="Add project" icon="plus" small quiet onPress={() => run("addProject")} /></row>
                </col>
            </col>
        );
    }
    return (
        <col key="home-projects" w="full" gap={4}>
            {heading}
            {active.length === 0 ? <text type="body" color="ink2" pb={8}>No project has moved in the last week.</text> : null}
            {active.map((p) => <ProjectRow p={p} />)}
            {quiet.length > 0 ? (
                <row key="home-quiet" gap={8} px={8} py={8} radius={6} align="center" hover="hover" onPress={() => { quietOpen = !quietOpen; }}>
                    <icon name={quietOpen ? "chevron-down" : "chevron-right"} size={12} />
                    <text type="meta" color="ink2">{`Quiet projects (${quiet.length})`}</text>
                </row>
            ) : null}
            {quietOpen ? quiet.map((p) => <ProjectRow p={p} />) : null}
        </col>
    );
}

export function render() {
    const hours = (p: Project) => p.active?.hours ?? Infinity;
    const all = [...app.projects].sort((a, b) => (hours(a) === hours(b) ? (a.name < b.name ? -1 : 1) : hours(a) - hours(b)));
    const active = all.filter((p) => hours(p) <= WEEK);
    const quiet = all.filter((p) => hours(p) > WEEK);
    return (
        <col w="full" align="center">
            <col w="full" maxW={824} gap={32} px={32} pt={24} pb={48}>
                <Header projects={active.length} />
                <YourMove />
                <Projects active={active} quiet={quiet} />
            </col>
        </col>
    );
}

export const saveHotState = () => ({ allNeeds, quietOpen });
export function loadHotState(was: { allNeeds: boolean; quietOpen: boolean }) {
    ({ allNeeds, quietOpen } = was);
}
