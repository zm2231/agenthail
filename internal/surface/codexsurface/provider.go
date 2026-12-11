package codexsurface

import (
	"path/filepath"

	"github.com/BurntSushi/toml"
)

// "" for one of Codex's built-in providers, which name no base URL here.
func (c *Codex) ProviderBaseURL() string {
	var config struct {
		Provider  string `toml:"model_provider"`
		Providers map[string]struct {
			BaseURL string `toml:"base_url"`
		} `toml:"model_providers"`
	}
	if _, err := toml.DecodeFile(filepath.Join(c.home.Codex, "config.toml"), &config); err != nil {
		return ""
	}
	return config.Providers[config.Provider].BaseURL
}
