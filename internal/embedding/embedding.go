package embedding

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"math"
	"net/http"
	"net/url"
	"strings"

	"github.com/zm2231/agenthail/internal/surface"
)

const (
	ConfigKey = "ledgerEmbeddings"

	DefaultHoldAbove = 0.80

	answerBytes = 64 << 20
	inputRunes  = 8000
)

type Config struct {
	URL   string `json:"url"`
	Model string `json:"model"`
	// HoldAbove is the similarity at or above which an agent's add waits for it
	// to confirm the item is new.
	HoldAbove float64 `json:"holdAbove"`
}

func LoadConfig(home string) (Config, bool, error) {
	all, err := surface.ReadAgenthailConfig(home)
	if err != nil {
		return Config{}, false, err
	}
	raw, ok := all[ConfigKey]
	if !ok {
		return Config{}, false, nil
	}
	var read struct {
		URL       string   `json:"url"`
		Model     string   `json:"model"`
		HoldAbove *float64 `json:"holdAbove"`
	}
	if err := json.Unmarshal(raw, &read); err != nil {
		return Config{}, false, invalid(home)
	}
	c := Config{URL: strings.TrimSpace(read.URL), Model: strings.TrimSpace(read.Model), HoldAbove: DefaultHoldAbove}
	if read.HoldAbove != nil {
		c.HoldAbove = *read.HoldAbove
	}
	parsed, err := url.Parse(c.URL)
	if err != nil || (parsed.Scheme != "http" && parsed.Scheme != "https") || parsed.Host == "" || c.Model == "" || c.HoldAbove <= 0 || c.HoldAbove > 1 {
		return Config{}, false, invalid(home)
	}
	return c, true, nil
}

func invalid(home string) error {
	return fmt.Errorf("the Agenthail config %s: %s must be {\"url\": \"http(s)://host:port\", \"model\": \"...\", \"holdAbove\": 0.80}, holdAbove optional, above 0 and at most 1",
		surface.AgenthailConfigPath(home), ConfigKey)
}

type Client struct {
	Config Config
	HTTP   *http.Client
}

type request struct {
	Model string   `json:"model"`
	Input []string `json:"input"`
}

type response struct {
	Data []struct {
		Index     int       `json:"index"`
		Embedding []float32 `json:"embedding"`
	} `json:"data"`
}

// Embed returns one unit-length vector per text, in order.
func (c Client) Embed(ctx context.Context, texts []string) ([][]float32, error) {
	input := make([]string, len(texts))
	for i, t := range texts {
		if runes := []rune(t); len(runes) > inputRunes {
			t = string(runes[:inputRunes])
		}
		input[i] = t
	}
	body, err := json.Marshal(request{Model: c.Config.Model, Input: input})
	if err != nil {
		return nil, err
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, strings.TrimRight(c.Config.URL, "/")+"/v1/embeddings", bytes.NewReader(body))
	if err != nil {
		return nil, err
	}
	req.Header.Set("Content-Type", "application/json")
	client := c.HTTP
	if client == nil {
		client = http.DefaultClient
	}
	resp, err := client.Do(req)
	if err != nil {
		return nil, err
	}
	defer resp.Body.Close()
	data, err := io.ReadAll(io.LimitReader(resp.Body, answerBytes))
	if err != nil {
		return nil, err
	}
	if resp.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("embeddings %s: %s", resp.Status, strings.TrimSpace(string(data[:min(len(data), 300)])))
	}
	var answer response
	if err := json.Unmarshal(data, &answer); err != nil {
		return nil, fmt.Errorf("embeddings answer: %w", err)
	}
	if len(answer.Data) != len(texts) {
		return nil, fmt.Errorf("embeddings answered %d vectors for %d texts", len(answer.Data), len(texts))
	}
	out := make([][]float32, len(texts))
	for _, d := range answer.Data {
		if d.Index < 0 || d.Index >= len(out) || out[d.Index] != nil || len(d.Embedding) == 0 {
			return nil, fmt.Errorf("embeddings answer has a bad or repeated index %d", d.Index)
		}
		out[d.Index] = unit(d.Embedding)
	}
	return out, nil
}

func unit(v []float32) []float32 {
	var sum float64
	for _, x := range v {
		sum += float64(x) * float64(x)
	}
	if sum == 0 {
		return v
	}
	n := float32(1 / math.Sqrt(sum))
	for i := range v {
		v[i] *= n
	}
	return v
}
