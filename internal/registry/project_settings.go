package registry

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
	"strings"
	"time"
	"unicode/utf8"
)

// ProjectSetting is one named setting of a project. A shared project's
// settings reach every paired host; of two records for one setting the later
// wins, the origin host breaking a tie. ChangedBy names who set it, as the
// origin host worded it, empty for the person.
type ProjectSetting struct {
	Project    string    `json:"project"`
	Name       string    `json:"name"`
	Value      string    `json:"value"`
	ChangedAt  time.Time `json:"changedAt"`
	OriginHost string    `json:"originHost"`
	ChangedBy  string    `json:"changedBy,omitempty"`
}

const (
	ProjectSettingMCP = "mcp"
	ProjectMCPOn      = "on"
	ProjectMCPOff     = "off"
	// ProjectSettingRules is the project's standing rules, given to every
	// session in it; empty is none.
	ProjectSettingRules = "rules"
	ProjectRulesLimit   = 4096
	// ProjectSettingWorktreeBase is the ref a worktree spawn given no base
	// starts from, fetched first when it names a remote's branch; empty
	// starts from the spawning checkout's HEAD.
	ProjectSettingWorktreeBase = "worktree-base"
	// ProjectSettingWorktreePrefix starts the branch of a worktree spawn
	// given no branch; empty is the "ah/" Agenthail uses by default.
	ProjectSettingWorktreePrefix = "worktree-prefix"
	// ProjectSettingAccounts is the proxy account each provider's sessions
	// in the project start on, as a JSON object of AccountPin by provider;
	// empty leaves every provider to its proxy's own pick.
	ProjectSettingAccounts = "accounts"
)

// The first of Values is the value of a project nobody has set; a setting
// without Values is empty when unset.
type projectSettingKind struct {
	Values []string
	Valid  func(string) error
}

var projectSettingKinds = map[string]projectSettingKind{
	ProjectSettingMCP:            {Values: []string{ProjectMCPOn, ProjectMCPOff}},
	ProjectSettingWorktreeBase:   {Valid: refName},
	ProjectSettingWorktreePrefix: {Valid: branchPrefix},
	ProjectSettingRules:          {Valid: rulesText},
	ProjectSettingAccounts:       {Valid: accountsValue},
}

func accountsValue(value string) error {
	_, err := ParseProjectAccounts(value)
	return err
}

func ParseProjectAccounts(value string) (map[string]AccountPin, error) {
	accounts := map[string]AccountPin{}
	if value == "" {
		return accounts, nil
	}
	if err := json.Unmarshal([]byte(value), &accounts); err != nil {
		return nil, fmt.Errorf("accounts is a JSON object of account pins by provider: %w", err)
	}
	for provider, pin := range accounts {
		if err := pin.valid(); err != nil || pin.Provider != provider || pin.Automatic() {
			return nil, fmt.Errorf("the %s account pin needs provider %q, a proxy, an account and a prefix without a slash", provider, provider)
		}
	}
	return accounts, nil
}

func rulesText(value string) error {
	if len(value) > ProjectRulesLimit || !utf8.ValidString(value) {
		return fmt.Errorf("project rules are UTF-8 text of at most %d bytes", ProjectRulesLimit)
	}
	return nil
}

// refName follows git's check-ref-format rules.
func refName(value string) error {
	if value == "" {
		return nil
	}
	if !validRefName(value) {
		return fmt.Errorf("%q is not a ref name", value)
	}
	return nil
}

func branchPrefix(value string) error {
	if value == "" {
		return nil
	}
	if !validRefName(value + "x") {
		return fmt.Errorf("%q cannot start a branch name", value)
	}
	return nil
}

func validRefName(value string) bool {
	if value == "@" || strings.HasPrefix(value, "-") || strings.HasSuffix(value, ".") || strings.Contains(value, "..") || strings.Contains(value, "@{") {
		return false
	}
	for _, component := range strings.Split(value, "/") {
		if component == "" || strings.HasPrefix(component, ".") || strings.HasSuffix(component, ".lock") {
			return false
		}
	}
	for _, r := range value {
		if r <= ' ' || r == 0x7f || strings.ContainsRune(`~^:?*[\`, r) {
			return false
		}
	}
	return true
}

func checkProjectSetting(name, value string) error {
	kind, known := projectSettingKinds[name]
	switch {
	case !known:
		names := make([]string, 0, len(projectSettingKinds))
		for name := range projectSettingKinds {
			names = append(names, name)
		}
		slices.Sort(names)
		return fmt.Errorf("a project has no setting %q; its settings are %s", name, strings.Join(names, ", "))
	case kind.Values != nil && !slices.Contains(kind.Values, value):
		return fmt.Errorf("%s can be %v", name, kind.Values)
	case kind.Valid != nil:
		if err := kind.Valid(value); err != nil {
			return fmt.Errorf("%s: %w", name, err)
		}
	}
	return nil
}

func unsetProjectSetting(name string) string {
	if values := projectSettingKinds[name].Values; len(values) > 0 {
		return values[0]
	}
	return ""
}

func (s ProjectSetting) newerThan(other ProjectSetting) bool {
	if !s.ChangedAt.Equal(other.ChangedAt) {
		return s.ChangedAt.After(other.ChangedAt)
	}
	return s.OriginHost > other.OriginHost
}

const projectSettingColumns = `project_id,name,value,changed_at_ms,origin_host,changed_by`

func (r *Registry) ProjectSettings() ([]ProjectSetting, error) {
	rows, err := r.read.Query(`SELECT ` + projectSettingColumns + ` FROM project_settings ORDER BY project_id,name`)
	if err != nil {
		return nil, err
	}
	return appendRows([]ProjectSetting{}, rows, scanProjectSetting)
}

// ProjectSettingValue is the setting's value, or its default when nobody has
// set it.
func (r *Registry) ProjectSettingValue(project, name string) (string, error) {
	return projectSettingValue(r.read, project, name)
}

func projectSettingValue(db *sql.DB, project, name string) (string, error) {
	var value string
	err := db.QueryRow(`SELECT value FROM project_settings WHERE project_id=? AND name=?`, project, name).Scan(&value)
	if errors.Is(err, sql.ErrNoRows) {
		return unsetProjectSetting(name), nil
	}
	return value, err
}

// ProjectSettingRecord is the setting as last set, if anyone set it.
func (r *Registry) ProjectSettingRecord(project, name string) (ProjectSetting, bool, error) {
	setting, err := scanProjectSetting(r.read.QueryRow(`SELECT `+projectSettingColumns+` FROM project_settings WHERE project_id=? AND name=?`, project, name))
	if errors.Is(err, sql.ErrNoRows) {
		return ProjectSetting{}, false, nil
	}
	return setting, err == nil, err
}

func (r *Registry) SetProjectSetting(project, name, value, changedBy string) (ProjectSetting, error) {
	if project == "" {
		return ProjectSetting{}, fmt.Errorf("a setting needs its project")
	}
	if err := checkProjectSetting(name, value); err != nil {
		return ProjectSetting{}, err
	}
	identity, err := r.HostIdentity()
	if err != nil {
		return ProjectSetting{}, fmt.Errorf("read this host's identity: %w", err)
	}
	setting := ProjectSetting{Project: project, Name: name, Value: value, ChangedAt: r.now().Truncate(time.Millisecond), OriginHost: identity.ID, ChangedBy: changedBy}
	tx, err := r.db.Begin()
	if err != nil {
		return ProjectSetting{}, err
	}
	defer tx.Rollback()
	if current, found, err := projectSettingTx(tx, project, name); err != nil {
		return ProjectSetting{}, err
	} else if found && !setting.ChangedAt.After(current.ChangedAt) {
		setting.ChangedAt = current.ChangedAt.Add(time.Millisecond)
	}
	if err := putProjectSettingTx(tx, setting); err != nil {
		return ProjectSetting{}, err
	}
	return setting, tx.Commit()
}

func (r *Registry) AdoptProjectSettings(settings []ProjectSetting) (bool, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return false, err
	}
	defer tx.Rollback()
	changed := false
	for _, setting := range settings {
		if !SharedProjectID(setting.Project) || setting.OriginHost == "" || checkProjectSetting(setting.Name, setting.Value) != nil {
			continue
		}
		if setting.Project, err = movedProjectID(tx, setting.Project); err != nil {
			return false, err
		}
		current, found, err := projectSettingTx(tx, setting.Project, setting.Name)
		if err != nil {
			return false, err
		}
		if found && !setting.newerThan(current) {
			continue
		}
		if err := putProjectSettingTx(tx, setting); err != nil {
			return false, err
		}
		changed = true
	}
	if !changed {
		return false, nil
	}
	return true, tx.Commit()
}

func scanProjectSetting(row rowScanner) (ProjectSetting, error) {
	var setting ProjectSetting
	var at int64
	err := row.Scan(&setting.Project, &setting.Name, &setting.Value, &at, &setting.OriginHost, &setting.ChangedBy)
	setting.ChangedAt = time.UnixMilli(at)
	return setting, err
}

func projectSettingTx(tx *sql.Tx, project, name string) (ProjectSetting, bool, error) {
	setting, err := scanProjectSetting(tx.QueryRow(`SELECT `+projectSettingColumns+` FROM project_settings WHERE project_id=? AND name=?`, project, name))
	if errors.Is(err, sql.ErrNoRows) {
		return ProjectSetting{}, false, nil
	}
	return setting, err == nil, err
}

func putProjectSettingTx(tx *sql.Tx, setting ProjectSetting) error {
	if _, err := tx.Exec(`INSERT INTO project_settings(`+projectSettingColumns+`) VALUES(?,?,?,?,?,?)
		ON CONFLICT(project_id,name) DO UPDATE SET value=excluded.value, changed_at_ms=excluded.changed_at_ms, origin_host=excluded.origin_host, changed_by=excluded.changed_by`,
		setting.Project, setting.Name, setting.Value, setting.ChangedAt.UnixMilli(), setting.OriginHost, setting.ChangedBy); err != nil {
		return err
	}
	if !SharedProjectID(setting.Project) {
		return nil
	}
	payload, err := json.Marshal(setting)
	if err != nil {
		return err
	}
	_, _, err = appendCatalogEventTx(tx, CatalogEvent{DedupeKey: fmt.Sprintf("project.setting:%s:%s:%d:%s", setting.Project, setting.Name, setting.ChangedAt.UnixMilli(), setting.OriginHost), Type: "project.setting", EntityID: setting.Project, Payload: payload})
	return err
}

// A moved project keeps its settings under its new key, except one the new
// key already has.
func moveProjectSettingsTx(tx *sql.Tx, move ProjectMove) error {
	rows, err := tx.Query(`SELECT `+projectSettingColumns+` FROM project_settings WHERE project_id=?`, move.From)
	if err != nil {
		return err
	}
	settings, err := appendRows([]ProjectSetting{}, rows, scanProjectSetting)
	if err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM project_settings WHERE project_id=?`, move.From); err != nil {
		return err
	}
	for _, setting := range settings {
		if _, taken, err := projectSettingTx(tx, move.To, setting.Name); err != nil || taken {
			if err != nil {
				return err
			}
			continue
		}
		at := move.ChangedAt
		if !at.After(setting.ChangedAt) {
			at = setting.ChangedAt.Add(time.Millisecond)
		}
		if err := putProjectSettingTx(tx, ProjectSetting{Project: move.To, Name: setting.Name, Value: setting.Value, ChangedAt: at, OriginHost: move.OriginHost, ChangedBy: setting.ChangedBy}); err != nil {
			return err
		}
	}
	return nil
}
