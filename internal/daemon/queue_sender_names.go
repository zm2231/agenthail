package daemon

import (
	"slices"

	"github.com/zm2231/agenthail/internal/claudepeer"
	"github.com/zm2231/agenthail/internal/surface"
)

func (d *Daemon) queueSenderNames(source string) []string {
	if _, agenthail := surface.AgenthailSender(source, ""); agenthail || source == "" {
		return nil
	}
	target, err := d.Registry.ReplyTarget(source)
	if err != nil {
		return nil
	}
	address, err := d.Registry.Address(source)
	if err != nil {
		return nil
	}
	names := []string{source, address, surface.LabelName(address, source)}
	if canonical := d.coordinator().Canonical(source); canonical != source {
		names = append(names, canonical)
	}
	if session, err := d.Registry.Session(source); err == nil && session != nil {
		if shared, err := d.Registry.TitleShared(source, session.Name); target != "" || err == nil && !shared {
			names = append(names, surface.PeerDisplayName(claudepeer.SenderName(*session, target)))
		}
	}
	names = slices.DeleteFunc(names, func(name string) bool { return name == "" })
	slices.Sort(names)
	return slices.Compact(names)
}
