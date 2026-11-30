package claudesurface

import (
	"context"
	"path/filepath"

	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/surface"
)

const claudeCommandsUnavailable = "Commands run only when this session has Remote Control."

// Only a person's turn runs a command: the native peer socket other senders
// take refuses a message that starts with a slash.
func (c *Claude) Commands(ctx context.Context, sess *surface.Session) (*surface.RuntimeCommands, error) {
	if sess == nil || !c.canSendHumanTurn(sess) {
		return &surface.RuntimeCommands{Commands: []surface.RuntimeCommand{}, Unavailable: claudeCommandsUnavailable}, nil
	}
	if claudeHosted(sess) {
		readCtx, cancel := context.WithTimeout(ctx, claudeHostListTimeout)
		commands, _ := c.host.client.SessionCommands(readCtx, sess.ID)
		cancel()
		if commands != nil {
			return claudeRuntimeCommands(commands), nil
		}
	}
	if sess.Cwd == "" || c.host == nil {
		return &surface.RuntimeCommands{Commands: []surface.RuntimeCommand{}}, nil
	}
	configDir, err := c.listingConfigDir(ctx, sess)
	if err != nil {
		return nil, err
	}
	cwd := sess.Cwd
	if surface.FolderGone(cwd) {
		move, err := c.fallbackFolder(sess.ID, cwd)
		if err != nil {
			return &surface.RuntimeCommands{Commands: []surface.RuntimeCommand{}, Unavailable: err.Error()}, nil
		}
		cwd = move.Into
	}
	listing, err := c.host.client.ListCommands(ctx, cwd, configDir)
	if err != nil {
		return nil, err
	}
	return claudeRuntimeCommands(listing.Commands), nil
}

func (c *Claude) listingConfigDir(ctx context.Context, sess *surface.Session) (string, error) {
	root := ""
	if sess.Transcript != "" {
		root = claudeTranscriptRoot(sess.Transcript)
	} else {
		var err error
		if root, err = c.conversationRoot(ctx, sess.ID); err != nil {
			return "", err
		}
	}
	if root == "" {
		root = surface.ClaudeConfigDir(c.home)
	}
	return filepath.Clean(root), nil
}

func claudeRuntimeCommands(commands []claudehost.Command) *surface.RuntimeCommands {
	out := make([]surface.RuntimeCommand, 0, len(commands))
	for _, command := range commands {
		out = append(out, surface.RuntimeCommand{Name: command.Name, Description: command.Description, ArgumentHint: command.ArgumentHint, Insert: "/" + command.Name})
	}
	return &surface.RuntimeCommands{Commands: out}
}
