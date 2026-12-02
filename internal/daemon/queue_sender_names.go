package daemon

import (
	"slices"

	"github.com/zm2231/agenthail/internal/surface"
)

func (d *Daemon) queueSenderNames(source string) []string {
	if _, agenthail := surface.AgenthailSender(source, ""); agenthail || source == "" {
		return nil
	}
	names := []string{source}
	if target, err := d.Registry.ReplyTarget(source); err == nil {
		names = append(names, target)
	}
	if address, err := d.Registry.Address(source); err == nil {
		names = append(names, address)
	}
	if session, err := d.Registry.Session(source); err == nil && session != nil {
		names = append(names, session.Name)
	}
	names = slices.DeleteFunc(names, func(name string) bool { return name == "" })
	slices.Sort(names)
	return slices.Compact(names)
}
