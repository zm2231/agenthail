package registry

import (
	"context"
	"database/sql"
	"encoding/json"
	"time"
)

const (
	LaunchProcess = "process"
	LaunchCompose = "compose"

	// LaunchUntilTurn stops when the turn that started it completes;
	// LaunchUntilSettled when its session's work settles.
	LaunchUntilTurn    = "turn"
	LaunchUntilSettled = "settled"

	// LaunchRunning has processes, or for compose a project, that may still be
	// up. A stop asked of it sets StopReason until the stop runs.
	LaunchRunning = "running"
	LaunchExited  = "exited"
	// LaunchStopped was stopped by Agenthail, for StopReason.
	LaunchStopped = "stopped"
	// LaunchKept could not be stopped; StopDetail says what is left.
	LaunchKept = "kept"

	LaunchStopTurn    = "turn"
	LaunchStopSettled = "settled"
	LaunchStopAsked   = "asked"
)

type LaunchPort struct {
	Name string `json:"name"`
	Port int    `json:"port"`
	// Target is the container port a compose port publishes.
	Target  int    `json:"target,omitempty"`
	Service string `json:"service,omitempty"`
}

// Launch is a process group or compose project a session started through
// Agenthail, which stops it when the session's work settles.
type Launch struct {
	ID           string
	SessionID    string
	WorktreePath string
	Name         string
	Kind         string
	Argv         []string
	Cwd          string
	Lifetime     string
	PID          int
	PGID         int
	ProcessStart string
	// Marker is the secret every process of the launch carries; it is never
	// shown, so no other process can claim to be the launch's.
	Marker         string
	Ports          []LaunchPort
	Listening      []int
	ComposeProject string
	// ComposeArgs are the global compose arguments, files and project, that
	// name the project again for down.
	ComposeArgs []string
	Volumes     []string
	OutputDirs  []string
	State       string
	StopReason  string
	StopDetail  string
	ExitCode    *int
	LogPath     string
	StartedAt   time.Time
	EndedAt     time.Time
}

// presentationLaunchColumns are the work_launches columns a session row
// shows; changing one moves the presentation version.
const presentationLaunchColumns = `id,session_id,name,kind,cwd,lifetime,pid,ports,listening,compose_project,volumes,output_dirs,state,stop_reason,stop_detail,exit_code,log_path,started_at_ms,ended_at_ms`

const launchColumns = presentationLaunchColumns + `,worktree_path,argv,pgid,process_start,marker,compose_args`

func encodeLaunchList[T any](values []T) (string, error) {
	if len(values) == 0 {
		return "", nil
	}
	encoded, err := json.Marshal(values)
	return string(encoded), err
}

func decodeLaunchList[T any](raw string) ([]T, error) {
	if raw == "" {
		return nil, nil
	}
	var values []T
	return values, json.Unmarshal([]byte(raw), &values)
}

// BeginLaunch records a launch before its process starts, so a crash between
// the two leaves a row to reconcile, never a process nobody tracks.
func (r *Registry) BeginLaunch(launch Launch) error {
	argv, err := encodeLaunchList(launch.Argv)
	if err != nil {
		return err
	}
	ports, err := encodeLaunchList(launch.Ports)
	if err != nil {
		return err
	}
	composeArgs, err := encodeLaunchList(launch.ComposeArgs)
	if err != nil {
		return err
	}
	volumes, err := encodeLaunchList(launch.Volumes)
	if err != nil {
		return err
	}
	outputs, err := encodeLaunchList(launch.OutputDirs)
	if err != nil {
		return err
	}
	_, err = r.db.Exec(`INSERT INTO work_launches(id,session_id,worktree_path,name,kind,argv,cwd,lifetime,marker,ports,compose_project,compose_args,volumes,output_dirs,state,log_path,started_at_ms) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)`,
		launch.ID, launch.SessionID, launch.WorktreePath, launch.Name, launch.Kind, argv, launch.Cwd, launch.Lifetime, launch.Marker, ports, launch.ComposeProject, composeArgs, volumes, outputs, LaunchRunning, launch.LogPath, launch.StartedAt.UnixMilli())
	return err
}

func (r *Registry) SetLaunchProcess(id string, pid, pgid int, start string) error {
	_, err := r.db.Exec(`UPDATE work_launches SET pid=?,pgid=?,process_start=? WHERE id=?`, pid, pgid, start, id)
	return err
}

func (r *Registry) SetLaunchListening(id string, ports []int) (bool, error) {
	encoded, err := encodeLaunchList(ports)
	if err != nil {
		return false, err
	}
	result, err := r.db.Exec(`UPDATE work_launches SET listening=? WHERE id=? AND listening<>?`, encoded, id, encoded)
	if err != nil {
		return false, err
	}
	changed, err := result.RowsAffected()
	return changed == 1, err
}

func (r *Registry) SetLaunchExitCode(id string, code int) error {
	_, err := r.db.Exec(`UPDATE work_launches SET exit_code=? WHERE id=?`, code, id)
	return err
}

// EndLaunch moves a launch out of running, or a kept one to stopped once a
// later stop succeeds; false when it had already ended.
func (r *Registry) EndLaunch(id, state, detail string, at time.Time) (bool, error) {
	result, err := r.db.Exec(`UPDATE work_launches SET state=?,stop_detail=?,listening='',ended_at_ms=? WHERE id=? AND state IN (?,?)`, state, detail, at.UnixMilli(), id, LaunchRunning, LaunchKept)
	if err != nil {
		return false, err
	}
	ended, err := result.RowsAffected()
	return ended == 1, err
}

// ExitLaunch ends a launch whose processes are all gone, unless a stop was
// asked of it, whose outcome the stop records.
func (r *Registry) ExitLaunch(id string, at time.Time) (bool, error) {
	result, err := r.db.Exec(`UPDATE work_launches SET state=?,listening='',ended_at_ms=? WHERE id=? AND state=? AND stop_reason=''`, LaunchExited, at.UnixMilli(), id, LaunchRunning)
	if err != nil {
		return false, err
	}
	ended, err := result.RowsAffected()
	return ended == 1, err
}

// RequestLaunchStop marks a session's running launches with one of the
// lifetimes, started no later than before, due to stop for reason; it returns
// how many it marked.
func (r *Registry) RequestLaunchStop(sessionID string, lifetimes []string, reason string, before time.Time) (int, error) {
	encoded, err := json.Marshal(lifetimes)
	if err != nil {
		return 0, err
	}
	result, err := r.db.Exec(`UPDATE work_launches SET stop_reason=? WHERE session_id=? AND state=? AND stop_reason='' AND lifetime IN (SELECT value FROM json_each(?)) AND started_at_ms<=?`,
		reason, sessionID, LaunchRunning, string(encoded), before.UnixMilli())
	if err != nil {
		return 0, err
	}
	marked, err := result.RowsAffected()
	return int(marked), err
}

func (r *Registry) AskLaunchStop(id, reason string) error {
	_, err := r.db.Exec(`UPDATE work_launches SET stop_reason=? WHERE id=? AND stop_reason=''`, reason, id)
	return err
}

func (r *Registry) LaunchesToStop() ([]Launch, error) {
	return r.launches(`WHERE state=? AND stop_reason<>''`, LaunchRunning)
}

func (r *Registry) RunningLaunches() ([]Launch, error) {
	return r.launches(`WHERE state=?`, LaunchRunning)
}

// LaunchesOfWork are the launches a worktree's cleanup must see stopped
// first: its session's, and any session's running in a folder inside it,
// still running or kept.
func (r *Registry) LaunchesOfWork(sessionID, worktreePath string) ([]Launch, error) {
	return r.launches(`WHERE state IN (?,?) AND ((?<>'' AND session_id=?) OR cwd=? OR substr(cwd,1,length(?)+1)=?||'/')`, LaunchRunning, LaunchKept, sessionID, sessionID, worktreePath, worktreePath, worktreePath)
}

func (r *Registry) SessionLaunches(sessionID string) ([]Launch, error) {
	return r.launches(`WHERE session_id=?`, sessionID)
}

func (r *Registry) Launch(id string) (Launch, bool, error) {
	found, err := r.launches(`WHERE id=?`, id)
	if err != nil || len(found) == 0 {
		return Launch{}, false, err
	}
	return found[0], true, nil
}

func (r *Registry) HeldLaunchPorts() (map[int]bool, error) {
	live, err := r.launches(`WHERE state IN (?,?)`, LaunchRunning, LaunchKept)
	if err != nil {
		return nil, err
	}
	held := map[int]bool{}
	for _, launch := range live {
		for _, port := range launch.Ports {
			held[port.Port] = true
		}
	}
	return held, nil
}

// DropEndedLaunches deletes a session's ended launches named name, so a new
// launch takes the name, and launches that ended before cutoff; it returns
// the dropped rows so their logs can go too.
func (r *Registry) DropEndedLaunches(sessionID, name string, cutoff time.Time) ([]Launch, error) {
	where := `WHERE state IN (?,?) AND (ended_at_ms<? OR (session_id=? AND name=?))`
	args := []any{LaunchExited, LaunchStopped, cutoff.UnixMilli(), sessionID, name}
	dropped, err := r.launches(where, args...)
	if err != nil || len(dropped) == 0 {
		return nil, err
	}
	_, err = r.db.Exec(`DELETE FROM work_launches `+where, args...)
	return dropped, err
}

func (r *Registry) launches(where string, args ...any) ([]Launch, error) {
	return queryLaunches(r.read, where, args...)
}

func queryLaunches(q rowQuerier, where string, args ...any) ([]Launch, error) {
	return queryRows(q, nil, scanLaunch, `SELECT `+launchColumns+` FROM work_launches `+where+` ORDER BY started_at_ms,id`, args...)
}

func scanLaunch(row rowScanner) (Launch, error) {
	var argv, composeArgs, worktree, start, marker string
	var pgid int
	launch, err := scanLaunchFields(row, &worktree, &argv, &pgid, &start, &marker, &composeArgs)
	if err != nil {
		return Launch{}, err
	}
	launch.WorktreePath, launch.PGID, launch.ProcessStart, launch.Marker = worktree, pgid, start, marker
	if launch.Argv, err = decodeLaunchList[string](argv); err != nil {
		return Launch{}, err
	}
	if launch.ComposeArgs, err = decodeLaunchList[string](composeArgs); err != nil {
		return Launch{}, err
	}
	return launch, nil
}

func scanPresentedLaunch(row rowScanner) (Launch, error) {
	return scanLaunchFields(row)
}

// scanLaunchFields reads presentationLaunchColumns and then hidden, the
// columns a query selected after them.
func scanLaunchFields(row rowScanner, hidden ...any) (Launch, error) {
	var launch Launch
	var ports, listening, volumes, outputs string
	var exitCode sql.NullInt64
	var started, ended int64
	fields := []any{&launch.ID, &launch.SessionID, &launch.Name, &launch.Kind, &launch.Cwd, &launch.Lifetime, &launch.PID, &ports, &listening, &launch.ComposeProject, &volumes, &outputs,
		&launch.State, &launch.StopReason, &launch.StopDetail, &exitCode, &launch.LogPath, &started, &ended}
	if err := row.Scan(append(fields, hidden...)...); err != nil {
		return Launch{}, err
	}
	var err error
	if launch.Ports, err = decodeLaunchList[LaunchPort](ports); err != nil {
		return Launch{}, err
	}
	if launch.Listening, err = decodeLaunchList[int](listening); err != nil {
		return Launch{}, err
	}
	if launch.Volumes, err = decodeLaunchList[string](volumes); err != nil {
		return Launch{}, err
	}
	if launch.OutputDirs, err = decodeLaunchList[string](outputs); err != nil {
		return Launch{}, err
	}
	if exitCode.Valid {
		code := int(exitCode.Int64)
		launch.ExitCode = &code
	}
	launch.StartedAt = time.UnixMilli(started)
	if ended > 0 {
		launch.EndedAt = time.UnixMilli(ended)
	}
	return launch, nil
}

func launchesBySession(launches []Launch) map[string][]Launch {
	out := map[string][]Launch{}
	for _, launch := range launches {
		out[launch.SessionID] = append(out[launch.SessionID], launch)
	}
	return out
}

func presentationLaunches(ctx context.Context, tx *sql.Tx) (map[string][]Launch, error) {
	launches, err := queryPresentedLaunches(tx)
	if err != nil {
		return nil, err
	}
	return launchesBySession(launches), ctx.Err()
}

// SessionLaunchesAll is every session's launches as a session row shows them.
func (r *Registry) SessionLaunchesAll() (map[string][]Launch, error) {
	launches, err := queryPresentedLaunches(r.read)
	if err != nil {
		return nil, err
	}
	return launchesBySession(launches), nil
}

func queryPresentedLaunches(q rowQuerier) ([]Launch, error) {
	return queryRows(q, nil, scanPresentedLaunch, `SELECT `+presentationLaunchColumns+` FROM work_launches ORDER BY started_at_ms,id`)
}

// WorkContaining is the worktree, not yet removed, whose folder holds path.
func (r *Registry) WorkContaining(path string) (WorkRecord, bool, error) {
	records, err := r.workRecords(`WHERE cleanup<>? AND (worktree_path=? OR substr(?,1,length(worktree_path)+1)=worktree_path||'/')`, WorkCleanupRemoved, path, path)
	if err != nil || len(records) == 0 {
		return WorkRecord{}, false, err
	}
	return records[len(records)-1], true, nil
}
