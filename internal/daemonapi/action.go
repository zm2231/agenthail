package daemonapi

import "encoding/json"

const (
	PersonActionAPI      = "action"
	PersonActionSettings = "settings"
	PersonActionPairing  = "pairing"
)

// A PersonAction is the exact request a gated command sends the daemon: an
// action body for /api/v1/actions, or a settings body. Its scope is read from
// the body, never from what the caller says it touches.
type PersonAction struct {
	API  string          `json:"api"`
	Body json.RawMessage `json:"body"`
}

// ActionActorHeader carries who started an action when the daemon is not
// the first hop: the CLI through its local daemon, or a person on another
// host through that host's daemon.
const ActionActorHeader = "Agenthail-Actor"

// PersonHeader is a paired host vouching, with the value 1, that the person
// made the action it forwards: a paired device, the dashboard in a browser,
// or a program on the local socket outside every agent session.
const PersonHeader = "Agenthail-Person"

// CLIActor is how history names an action taken from the agenthail CLI.
const CLIActor = "the CLI"

const MCPClaimPath = "/api/v1/mcp/claim"
