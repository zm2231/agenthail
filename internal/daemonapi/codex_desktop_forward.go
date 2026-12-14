package daemonapi

import "github.com/zm2231/agenthail/internal/codexforward"

const CodexDesktopForwardPath = "/api/v1/codex-desktop-forward"

type CodexDesktopForward struct {
	Forward *codexforward.Status    `json:"forward,omitempty"`
	Env     *codexforward.EnvStatus `json:"env,omitempty"`
}
