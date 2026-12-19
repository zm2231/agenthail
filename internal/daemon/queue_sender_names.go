package daemon

import (
	"slices"

	"github.com/zm2231/agenthail/internal/claudepeer"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

type senderNamer struct {
	d      *Daemon
	owners map[string][]string
}

func (d *Daemon) queueSenderNamer(rows []registry.QueueRow) senderNamer {
	namer := senderNamer{d: d}
	if !slices.ContainsFunc(rows, func(row registry.QueueRow) bool { return agentSource(row.SourceSessionID) }) {
		return namer
	}
	identities, err := d.Registry.SenderIdentities()
	if err != nil {
		return namer
	}
	namer.owners = map[string][]string{}
	own := func(name, id string) {
		if name != "" && !slices.Contains(namer.owners[name], id) {
			namer.owners[name] = append(namer.owners[name], id)
		}
	}
	for _, reserved := range []string{surface.CLISenderName, surface.CLIChannelSender, surface.PeerDisplayName(surface.CLIPeerSender)} {
		own(reserved, surface.CLISessionID)
	}
	if person, err := d.Registry.PersonName(); err == nil {
		own(person, surface.PersonSessionID)
	}
	for _, identity := range identities {
		session := surface.Session{ID: identity.ID, Name: identity.Title, Surface: identity.Surface}
		for _, name := range []string{identity.ID, identity.Title, identity.Target, identity.Address, surface.LabelName(identity.Address, identity.ID),
			surface.PeerDisplayName(claudepeer.SenderName(session, "")), surface.PeerDisplayName(claudepeer.SenderName(session, identity.Target))} {
			own(name, identity.ID)
		}
	}
	return namer
}

func agentSource(source string) bool {
	_, agenthail := surface.AgenthailSender(source, "")
	return source != "" && !agenthail
}

func (n senderNamer) names(source string) *[]string {
	if n.owners == nil || !agentSource(source) {
		return nil
	}
	target, err := n.d.Registry.ReplyTarget(source)
	if err != nil {
		return nil
	}
	address, err := n.d.Registry.Address(source)
	if err != nil {
		return nil
	}
	sender := []string{source}
	if canonical := n.d.coordinator().Canonical(source); canonical != source {
		sender = append(sender, canonical)
	}
	names := []string{source, address, surface.LabelName(address, source)}
	if session, err := n.d.Registry.Session(source); err == nil && session != nil {
		names = append(names, surface.PeerDisplayName(claudepeer.SenderName(*session, target)))
	}
	names = slices.DeleteFunc(names, func(name string) bool {
		return name == "" || slices.ContainsFunc(n.owners[name], func(owner string) bool { return !slices.Contains(sender, owner) })
	})
	slices.Sort(names)
	names = slices.Compact(names)
	return &names
}
