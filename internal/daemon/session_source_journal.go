package daemon

import (
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

const (
	sessionJournalRetentionCount = 2048
	sessionJournalRetentionBytes = 8 << 20
	sessionStreamBodyBytes       = 16 << 10
	sessionBodyRangeBytes        = 256 << 10
)

func (s *sessionSource) append(event surface.StreamEvent) {
	if event.Kind == "commands" && s.commandsStored(event.Commands) {
		return
	}
	if event.Context != nil {
		current := s.session
		if refreshed, err := s.manager.registry.Session(s.session.ID); err == nil {
			current = *refreshed
		}
		if provider, ok := s.adapter.(surface.ContextUsageProvider); ok {
			if usage, err := provider.ContextUsage(s.ctx, &current); err == nil && usage != nil {
				event.Context = usage
			}
		}
		if s.contextStored(event.Context) {
			return
		}
	}
	if err := s.attributeCodexInput(&event); err != nil {
		s.mu.Lock()
		s.appendFailed = true
		s.mu.Unlock()
		s.appendSourceError(fmt.Errorf("session journal append failed: %w", err))
		return
	}
	s.mu.Lock()
	payload, bodyKey := s.normalizeLocked(event)
	previous := s.streamedBodies.get(bodyKey)
	s.mu.Unlock()
	var written *streamedBody
	var changed bool
	var err error
	if bodyKey != "" {
		written, changed, err = s.persistBody(payload, previous, payload.text)
	} else {
		_, changed, err = s.persist(payload)
	}
	if err != nil {
		s.mu.Lock()
		s.appendFailed = true
		s.mu.Unlock()
		s.appendSourceError(fmt.Errorf("session journal append failed: %w", err))
		return
	}
	if bodyKey != "" {
		s.mu.Lock()
		s.streamedBodies.put(bodyKey, written)
		s.mu.Unlock()
	}
	if changed {
		s.wakeFollowers()
	}
	if s.manager.prompts != nil {
		s.manager.prompts(s.session, payload)
	}
}

func (s *sessionSource) persist(payload sessionJournalPayload) (registry.SessionJournalEntry, bool, error) {
	entry, err := sessionJournalEntry(s.session.ID, payload)
	if err != nil {
		return registry.SessionJournalEntry{}, false, err
	}
	return s.manager.registry.AppendSessionJournalEntry(entry, registry.SessionJournalRetention{Count: sessionJournalRetentionCount, Bytes: sessionJournalRetentionBytes})
}

func sessionJournalEntry(sessionID string, payload sessionJournalPayload) (registry.SessionJournalEntry, error) {
	return sessionJournalEntryWithRef(sessionID, payload, "")
}

func sessionJournalEntryWithRef(sessionID string, payload sessionJournalPayload, ref string) (registry.SessionJournalEntry, error) {
	fullBody := []byte(payload.Body)
	if len(fullBody) <= sessionStreamBodyBytes {
		encoded, err := json.Marshal(payload)
		return registry.SessionJournalEntry{SessionID: sessionID, Kind: payload.Kind, ProviderKey: payload.ProviderKey, Payload: encoded, ObservedAt: time.Now().UTC()}, err
	}
	cutJournalBody(&payload, fullBody)
	if ref != "" {
		payload.BodyRef = ref
	} else if minted, refErr := newSessionBodyRef(); refErr == nil {
		payload.BodyRef = minted
	}
	encoded, err := json.Marshal(payload)
	if err != nil {
		return registry.SessionJournalEntry{}, err
	}
	if payload.BodyRef == "" || len(encoded)+len(fullBody) > sessionJournalRetentionBytes {
		payload.BodyRef = ""
		payload.TruncationReason = "full_body_not_retained"
		encoded, err = json.Marshal(payload)
		fullBody = nil
	}
	return registry.SessionJournalEntry{SessionID: sessionID, Kind: payload.Kind, ProviderKey: payload.ProviderKey, Payload: encoded, BodyRef: payload.BodyRef, FullBody: fullBody, ObservedAt: time.Now().UTC()}, err
}

func newSessionBodyRef() (string, error) {
	bytes := make([]byte, 24)
	if _, err := rand.Read(bytes); err != nil {
		return "", err
	}
	return hex.EncodeToString(bytes), nil
}
