package cliproxyapi

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/url"
	"strings"

	"github.com/zm2231/agenthail/internal/proxyacct"
)

func (c *Client) SetPreference(ctx context.Context, account string, preference float64) error {
	_, err := c.manage(ctx, http.MethodPatch, "/v0/management/auth-files/fields", map[string]any{"name": account, "quota_preference": preference})
	return err
}

func (c *Client) ReleaseSessions(ctx context.Context, account string) error {
	_, err := c.manage(ctx, http.MethodPost, "/v0/management/auth-files/release-sessions", map[string]string{"name": account})
	return err
}

func (c *Client) SetDisabled(ctx context.Context, account string, disabled bool) error {
	_, err := c.manage(ctx, http.MethodPatch, "/v0/management/auth-files/status", map[string]any{"name": account, "disabled": disabled})
	return err
}

func (c *Client) SetPrefix(ctx context.Context, account, prefix string) error {
	_, err := c.manage(ctx, http.MethodPatch, "/v0/management/auth-files/fields", map[string]any{"name": account, "prefix": prefix})
	return err
}

// The proxy's account list omits the prefix; a prefixed account serves each
// model as "<prefix>/<model>".
func (c *Client) Prefix(ctx context.Context, account string) (string, error) {
	body, err := c.manage(ctx, http.MethodGet, "/v0/management/auth-files/models?name="+url.QueryEscape(account), nil)
	if err != nil {
		return "", err
	}
	var answer struct {
		Models []struct {
			ID string `json:"id"`
		} `json:"models"`
	}
	if err := json.Unmarshal(body, &answer); err != nil {
		return "", &proxyacct.Error{Problem: proxyacct.UnknownAnswer, Err: fmt.Errorf("auth-files models answer is not the expected JSON: %w", err)}
	}
	for _, model := range answer.Models {
		if prefix, _, ok := strings.Cut(model.ID, "/"); ok && prefix != "" {
			return prefix, nil
		}
	}
	return "", nil
}

// When true, a prefixed account serves only requests naming its prefix, so
// prefixing it takes it out of the proxy's own pick.
func (c *Client) ForcesPrefix(ctx context.Context) (bool, error) {
	body, err := c.manage(ctx, http.MethodGet, "/v0/management/force-model-prefix", nil)
	if err != nil {
		return false, err
	}
	var answer struct {
		Force *bool `json:"force-model-prefix"`
	}
	if err := json.Unmarshal(body, &answer); err != nil || answer.Force == nil {
		return false, &proxyacct.Error{Problem: proxyacct.UnknownAnswer, Err: fmt.Errorf("force-model-prefix answer is not the expected JSON")}
	}
	return *answer.Force, nil
}

// ClientKeys are the keys the proxy takes from clients in place of an
// Anthropic token.
func (c *Client) ClientKeys(ctx context.Context) ([]string, error) {
	body, err := c.manage(ctx, http.MethodGet, "/v0/management/api-keys", nil)
	if err != nil {
		return nil, err
	}
	var answer struct {
		Keys []string `json:"api-keys"`
	}
	if err := json.Unmarshal(body, &answer); err != nil {
		return nil, &proxyacct.Error{Problem: proxyacct.UnknownAnswer, Err: fmt.Errorf("api-keys answer is not the expected JSON: %w", err)}
	}
	return answer.Keys, nil
}
