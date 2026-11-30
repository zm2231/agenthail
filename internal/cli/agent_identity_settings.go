package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/registry"
)

func (a *App) setIdentitySettings(name, sendMode string, jsonOut bool) error {
	client, err := a.localDaemonAPI()
	if err != nil {
		return err
	}
	ctx, cancel := context.WithTimeout(context.Background(), rolesTimeout)
	defer cancel()
	body, _, err := client.call(ctx, http.MethodPost, daemonapi.IdentitySettingsPath, nil, daemonapi.IdentitySettingsRequest{Identity: name, SendMode: sendMode}, nil)
	if err != nil {
		return err
	}
	var result daemonapi.IdentitySettingsResult
	if err := json.Unmarshal(body, &result); err != nil {
		return err
	}
	if jsonOut {
		return emit(result)
	}
	if result.SendMode == registry.SendModeDefault {
		fmt.Printf("@%s's sends with no mode now follow the busy-delivery setting\n", result.Identity)
		return nil
	}
	fmt.Printf("@%s's sends with no mode now go %s\n", result.Identity, result.SendMode)
	return nil
}
