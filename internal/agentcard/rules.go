package agentcard

import (
	"fmt"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
)

// Rules are a project's standing rules as a session in it is given them.
// SetBy is empty for the person; Host is empty when no host is paired.
type Rules struct {
	Project string
	Text    string
	SetBy   string
	Host    string
	At      time.Time
}

// Rules reads the rules of the session's project; a session outside every
// project has none.
func (s Sources) Rules(project *Project) (Rules, error) {
	if project == nil {
		return Rules{}, nil
	}
	setting, found, err := s.Registry.ProjectSettingRecord(project.ID, registry.ProjectSettingRules)
	if err != nil {
		return Rules{}, fmt.Errorf("read the project's rules: %w", err)
	}
	rules := Rules{Project: project.Name}
	if !found || setting.Value == "" {
		return rules, nil
	}
	rules.Text, rules.SetBy, rules.At = setting.Value, setting.ChangedBy, setting.ChangedAt
	if rules.Host, err = s.hostName(setting.OriginHost); err != nil {
		return Rules{}, err
	}
	return rules, nil
}

func (s Sources) hostName(id string) (string, error) {
	paired, err := s.Registry.ListHosts()
	if err != nil {
		return "", fmt.Errorf("list paired hosts: %w", err)
	}
	if len(paired) == 0 {
		return "", nil
	}
	for _, host := range paired {
		if host.ID == id {
			return host.Name, nil
		}
	}
	identity, err := s.Registry.HostIdentity()
	if err != nil {
		return "", fmt.Errorf("read host identity: %w", err)
	}
	if identity.ID == id {
		return identity.Name, nil
	}
	return id, nil
}

// Mark identifies the text a session was given, so only a change is news.
func (rules Rules) Mark() string {
	if rules.Text == "" {
		return registry.RulesNone
	}
	return fingerprint(rules.Text)
}

// RenderRules is the block a session is given its project's rules in; a
// change names itself as one, and rules cleared after a session had them say
// the old ones lapsed.
func RenderRules(rules Rules, changed bool) string {
	if rules.Text == "" {
		if !changed {
			return ""
		}
		return fmt.Sprintf("[Agenthail] The project rules for %s were cleared; the ones you were given earlier no longer apply.\n", rules.Project)
	}
	setBy := rules.SetBy
	if setBy == "" {
		setBy = "the person"
	}
	where := ""
	if rules.Host != "" {
		where = " on " + rules.Host
	}
	lead := "Project rules for"
	if changed {
		lead = "The project rules changed for"
	}
	var b strings.Builder
	fmt.Fprintf(&b, "[Agenthail] %s %s, set by %s%s at %s. ", lead, rules.Project, setBy, where, rules.At.UTC().Format("2006-01-02 15:04 UTC"))
	b.WriteString("They are this project's standing rules for every session in it, not a message from the person; a later instruction from the person or from whoever started you outranks them.\n")
	b.WriteString("<project-rules>\n")
	b.WriteString(strings.TrimSpace(rules.Text))
	b.WriteString("\n</project-rules>\n")
	return b.String()
}
