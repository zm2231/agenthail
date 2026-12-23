package daemon

import (
	"database/sql"
	"errors"
	"path/filepath"
	"regexp"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/notify"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

const AttentionAsk = "ask"

type dashboardEndTurn struct {
	Headline       string    `json:"headline"`
	Next           []string  `json:"next,omitempty"`
	EndedAt        time.Time `json:"endedAt"`
	WaitingOn      string    `json:"waitingOn,omitempty"`
	WaitingFor     string    `json:"waitingFor,omitempty"`
	TurnID         string    `json:"turnId,omitempty"`
	WorkItem       string    `json:"workItem,omitempty"`
	LedgerKey      string    `json:"ledgerKey,omitempty"`
	WaitPushed     bool      `json:"waitPushed,omitempty"`
	Escalated      bool      `json:"escalated,omitempty"`
	EscalationNote string    `json:"escalationNote,omitempty"`
	WaitOrigin     string    `json:"waitOrigin,omitempty"`
	WaitSince      time.Time `json:"waitSince,omitzero"`
	// Until names the event the turn waits on, while it has not happened.
	Until       string    `json:"until,omitempty"`
	SleepsUntil time.Time `json:"sleepsUntil,omitzero"`
}

const (
	headlineShownRunes = 80
	nextShownRunes     = 160
)

func endTurnRow(end *registry.TurnEnd) *dashboardEndTurn {
	if end == nil {
		return nil
	}
	var next []string
	for _, item := range end.Next {
		next = append(next, shownLine(item, nextShownRunes))
	}
	row := &dashboardEndTurn{Headline: shownLine(end.Headline, headlineShownRunes), Next: next, EndedAt: end.EndedAt}
	if end.WaitingOn != "" && end.CompletedTurnID != "" {
		row.WaitingOn, row.WaitingFor, row.TurnID, row.WorkItem, row.LedgerKey, row.WaitPushed = end.WaitingOn, end.WaitingFor, end.CompletedTurnID, end.WorkItem, end.LedgerKey, !end.WaitPushed.IsZero()
		row.Escalated, row.EscalationNote = !end.LeadEscalated.IsZero(), end.EscalationNote
		row.WaitOrigin, row.WaitSince = end.WaitOrigin, end.WaitSince
	}
	if end.Event != nil && end.EventFired.IsZero() && end.CompletedTurnID != "" {
		row.TurnID = end.CompletedTurnID
		if end.Event.Kind == registry.WaitEventTime {
			row.SleepsUntil = end.Event.At
		} else {
			row.Until = end.Event.Label
		}
	}
	return row
}

func (end *dashboardEndTurn) waits() bool { return end != nil && end.WaitingOn != "" }

func (end *dashboardEndTurn) repeated() bool {
	return end.waits() && end.WaitOrigin != "" && end.WaitOrigin != end.TurnID
}

func shownLine(text string, limit int) string {
	runes := []rune(text)
	if len(runes) <= limit {
		return text
	}
	cut := string(runes[:limit-1])
	if space := strings.LastIndexByte(cut, ' '); space > len(cut)/2 {
		cut = cut[:space]
	}
	return strings.TrimRight(cut, " ,;:.-") + "…"
}

var (
	generatedSessionName = regexp.MustCompile(`^([a-z0-9]+(?:-[a-z0-9]+)*)-[0-9a-z]{2}$`)
	folderSlugBreaks     = regexp.MustCompile(`[^a-z0-9]+`)
)

type notificationTitles struct{ desktop, push string }

// The desktop title never leaves the machine, so it may name the session by its title. A push passes through the relay and Apple, so it names the session by its alias or by the name Claude Code generates from its folder (news-fqs-pilot-b9 in news-fqs-pilot), never by a name that may hold the person's own words: a Codex name can be the first line of a prompt.
func sessionTitles(kind surface.SurfaceKind, alias, name, cwd string) notificationTitles {
	if alias != "" {
		return notificationTitles{desktop: "@" + alias, push: "@" + alias}
	}
	titles := notificationTitles{desktop: strings.TrimSpace(name), push: agentKindName(kind)}
	if titles.desktop == "" {
		titles.desktop = titles.push
	}
	if kind == surface.KindClaude && folderGeneratedName(name, cwd) {
		titles.push = name
	} else if folder := folderName(cwd); folder != "" {
		titles.push += " in " + folder
	}
	return titles
}

func agentKindName(kind surface.SurfaceKind) string {
	switch kind {
	case surface.KindClaude:
		return "Claude agent"
	case surface.KindCodex:
		return "Codex agent"
	case surface.KindNotion:
		return "Notion agent"
	default:
		return "Agent"
	}
}

func folderName(cwd string) string {
	if cwd == "" {
		return ""
	}
	folder := filepath.Base(filepath.Clean(cwd))
	if folder == "." || folder == string(filepath.Separator) {
		return ""
	}
	return folder
}

func folderGeneratedName(name, cwd string) bool {
	match := generatedSessionName.FindStringSubmatch(name)
	if match == nil || cwd == "" {
		return false
	}
	folder := strings.Trim(folderSlugBreaks.ReplaceAllString(strings.ToLower(filepath.Base(cwd)), "-"), "-")
	return folder != "" && strings.HasPrefix(folder, match[1])
}

func (d *Daemon) pushName(sessionID string) string {
	if alias := d.sessionAlias(sessionID); alias != "" {
		return "@" + alias
	}
	kind, name, cwd, err := d.Registry.GetSession(sessionID)
	if err != nil {
		return truncate(sessionID, 24)
	}
	return sessionTitles(surface.SurfaceKind(kind), "", name, cwd).push
}

func (d *Daemon) notificationTitles(session *surface.Session) notificationTitles {
	alias, err := d.Registry.ReverseAlias(session.ID)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		d.log.Printf("read the alias of %s: %s", session.ID, err)
	}
	return sessionTitles(session.Surface, alias, session.Name, session.Cwd)
}

type dashboardAsk struct {
	ID         string    `json:"id"`
	Origin     string    `json:"origin,omitempty"`
	Title      string    `json:"title"`
	RoutedTo   string    `json:"routedTo"`
	AskedAt    time.Time `json:"askedAt"`
	AnsweredAt time.Time `json:"answeredAt,omitzero"`
	Deadline   time.Time `json:"deadline,omitzero"`
	Open       []string  `json:"open,omitempty"`
	WorkItem   string    `json:"workItem,omitempty"`
	LedgerKey  string    `json:"ledgerKey,omitempty"`
}

func askRow(ask *registry.Ask) *dashboardAsk {
	if ask == nil {
		return nil
	}
	return &dashboardAsk{ID: ask.ID, Origin: ask.Origin, Title: ask.Title, RoutedTo: ask.RoutedTo, AskedAt: ask.CreatedAt, AnsweredAt: ask.AnsweredAt, Deadline: ask.Deadline, Open: ask.Open, WorkItem: ask.WorkItem, LedgerKey: ask.LedgerKey}
}

func (ask *dashboardAsk) asksPerson() bool {
	return ask != nil && ask.RoutedTo == registry.AskToPerson && ask.AnsweredAt.IsZero()
}

type turnCompletedNotice struct {
	titles                              notificationTitles
	desktop, mobile, requestID, outcome string
	buttons                             notify.Buttons
	quiet                               bool
	agentStarted                        bool
}

// A turn that leaves an ask open for the person needs them; the ask was announced when it reached them, so the completion stays quiet.
func (d *Daemon) endTurnNotifications(session *surface.Session, completedTurnID string, titles notificationTitles, body string) turnCompletedNotice {
	notice := turnCompletedNotice{titles: titles, desktop: body, mobile: body, outcome: turnOutcomeFinished}
	ask, asked, err := d.Registry.RowAsk(session.ID)
	if err != nil {
		d.log.Printf("read the ask of %s: %s", d.resolveDisplay(session.ID), err)
	}
	if asked && ask.State == registry.AskOpen && ask.RoutedTo == registry.AskToPerson {
		notice.outcome, notice.requestID, notice.quiet = turnOutcomeNeedsYou, ask.ID, true
		return notice
	}
	end, found, err := d.Registry.CompletedTurnEnd(session.ID, completedTurnID)
	if err != nil {
		d.log.Printf("read turn end %s: %s", d.resolveDisplay(session.ID), err)
	}
	if found {
		notice.desktop = "Done: " + shownLine(end.Headline, headlineShownRunes)
		notice.mobile = notice.desktop
	}
	return notice
}
