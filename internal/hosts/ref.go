package hosts

import (
	"encoding/json"
	"strings"
)

// Separator joins a host and a session id at the API and CLI boundary. It
// never appears in stored keys: sessions are keyed by their raw id and owned
// through registry host_id.
const Separator = "::"

const (
	RepositoryPrefix = "repo:"
	SharedPrefix     = "shared:"
)

// ProjectKey reports an id that names the same project on every host, so it
// is never host-qualified even though it may contain Separator.
func ProjectKey(id string) bool {
	return len(id) > len(RepositoryPrefix) && strings.HasPrefix(id, RepositoryPrefix) || len(id) > len(SharedPrefix) && strings.HasPrefix(id, SharedPrefix)
}

func Qualify(hostID, sessionID string) string {
	if hostID == "" || sessionID == "" || strings.Contains(sessionID, Separator) || ProjectKey(sessionID) {
		return sessionID
	}
	return hostID + Separator + sessionID
}

func Split(ref string) (host, target string, ok bool) {
	host, target, ok = strings.Cut(ref, Separator)
	if !ok || host == "" || ProjectKey(ref) {
		return "", ref, false
	}
	return host, target, true
}

var qualifiedKeys = map[string]bool{"sessionId": true, "projectId": true, "parentId": true, "rootId": true, "fromSession": true, "toSession": true, "forkedFrom": true, "rekeyedTo": true}

func sessionReferenceKey(key string) bool {
	return qualifiedKeys[key] || strings.HasSuffix(key, "SessionId")
}

// QualifyJSON rewrites a remote host's response for this daemon's clients:
// session reference fields (sessionId, any key ending in SessionId, parentId,
// rootId, fromSession, toSession, rekeyedTo), the id of session-shaped
// objects (objects that also carry "surface") and the id of a "checkout"
// object become host-qualified. A reference the remote qualified with
// localID, this daemon's own host id, becomes the bare id this daemon lists
// it by. Every other value passes through unchanged.
func QualifyJSON(hostID, localID string, raw []byte) ([]byte, error) {
	var value any
	decoder := json.NewDecoder(strings.NewReader(string(raw)))
	decoder.UseNumber()
	if err := decoder.Decode(&value); err != nil {
		return nil, err
	}
	return json.Marshal(qualifyValue(hostID, localID, value))
}

func qualifyRef(hostID, localID, ref string) string {
	if host, id, qualified := Split(ref); qualified && localID != "" && strings.EqualFold(host, localID) {
		return id
	}
	return Qualify(hostID, ref)
}

func qualifyValue(hostID, localID string, value any) any {
	switch typed := value.(type) {
	case map[string]any:
		_, sessionShaped := typed["surface"]
		for key, item := range typed {
			if text, ok := item.(string); ok && (sessionReferenceKey(key) || (key == "id" && sessionShaped)) {
				typed[key] = qualifyRef(hostID, localID, text)
				continue
			}
			if checkout, ok := item.(map[string]any); ok && key == "checkout" {
				if id, ok := checkout["id"].(string); ok {
					checkout["id"] = qualifyRef(hostID, localID, id)
				}
			}
			typed[key] = qualifyValue(hostID, localID, item)
		}
		return typed
	case []any:
		for index, item := range typed {
			typed[index] = qualifyValue(hostID, localID, item)
		}
		return typed
	default:
		return value
	}
}
