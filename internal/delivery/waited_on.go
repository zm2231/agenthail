package delivery

import (
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

// WaitedOn names, for the sender, who answers a waiting session's wait: the session that holds it, or the person.
func WaitedOn(reg *registry.Registry, sessionID, sourceID string) string {
	var holder registry.WaitHolder
	if reg != nil {
		holder, _ = reg.WaitHolder(sessionID)
	}
	switch {
	case holder.SessionID != "" && holder.SessionID == publicSender(reg, sourceID):
		return "you"
	case holder.SessionID != "" && holder.Name != "":
		return holder.Name
	case holder.SessionID != "":
		return "its lead"
	case personSender(sourceID):
		return "you"
	default:
		return "the person"
	}
}

// AfterAnswer is when a message held for a wait on who delivers.
func AfterAnswer(who string) string {
	if who == "you" {
		return "after you answer"
	}
	return "after " + who + " answers"
}

// publicSender is the sender as a published row names a holder: qualified with its host when another host owns it.
func publicSender(reg *registry.Registry, sourceID string) string {
	if reg == nil || sourceID == "" {
		return sourceID
	}
	if owner, err := reg.SessionHost(sourceID); err == nil && owner != "" {
		return hosts.Qualify(owner, sourceID)
	}
	return sourceID
}

func personSender(sourceID string) bool {
	return sourceID == "" || sourceID == surface.PersonSessionID || sourceID == surface.CLISessionID
}

func waitingDetail(target, who string) string {
	return "Queued for " + target + ", which is waiting on " + who + "; sends " + AfterAnswer(who) + "."
}
