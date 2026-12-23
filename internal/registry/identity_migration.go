package registry

import (
	"database/sql"
	"encoding/json"
	"fmt"
	"path/filepath"
	"slices"
	"strings"

	"github.com/zm2231/agenthail/internal/surface"
)

// rekeyClaudeConversations is schema step 14. Claude rows were keyed by the
// Remote Control id of the process that registered them; a session id is now
// the conversation id Claude names the transcript after. Each such row moves
// to its conversation id with everything that references it. When the
// conversation already has a row, that row's alias wins. Rows without a
// transcript name no conversation: they are deleted when their id appears
// nowhere else and kept unchanged otherwise, so no alias, queued work or
// history is left pointing at a missing session.
// session_rekeys records each move so clients can follow ids they still hold.
func rekeyClaudeConversations(tx *sql.Tx) error {
	rows, err := tx.Query(`SELECT id,transcript FROM sessions WHERE surface=? AND (id LIKE 'session\_%' ESCAPE '\' OR id LIKE 'cse\_%' ESCAPE '\') ORDER BY updated_at DESC,registered_at DESC,rowid DESC`, string(surface.KindClaude))
	if err != nil {
		return err
	}
	type move struct{ old, new string }
	var moves []move
	var orphans []string
	for rows.Next() {
		var id, transcript string
		if err := rows.Scan(&id, &transcript); err != nil {
			rows.Close()
			return err
		}
		conversation := strings.TrimSuffix(filepath.Base(transcript), ".jsonl")
		if transcript == "" || conversation == "" || conversation == id {
			orphans = append(orphans, id)
			continue
		}
		moves = append(moves, move{id, conversation})
	}
	if err := rows.Close(); err != nil {
		return err
	}
	tables, err := existingTables(tx)
	if err != nil {
		return err
	}
	replacements := make([]string, 0, 2*len(moves))
	for _, m := range moves {
		if err := rekeySessionTx(tx, tables, m.old, m.new); err != nil {
			return fmt.Errorf("rekey Claude session %s to %s: %w", m.old, m.new, err)
		}
		replacements = append(replacements, m.old, m.new)
	}
	for _, id := range orphans {
		referenced, err := sessionReferencedTx(tx, id)
		if err != nil {
			return err
		}
		if referenced {
			continue
		}
		if _, err := tx.Exec(`DELETE FROM sessions WHERE id=?`, id); err != nil {
			return err
		}
	}
	if len(replacements) > 0 {
		replacer := strings.NewReplacer(replacements...)
		for table, columns := range map[string][]string{
			"catalog_events":          {"dedupe_key", "entity_id", "payload"},
			"daemon_events":           {"dedupe_key", "entity_id", "payload"},
			"daemon_event_items":      {"dedupe_key"},
			"action_receipts":         {"receipt"},
			"api_action_reservations": {"receipt"},
			"ledger_events":           {"actor_session_id", "payload"},
		} {
			if tables[table] {
				if err := rewriteSerializedTx(tx, table, columns, replacer); err != nil {
					return err
				}
			}
		}
	}
	if tables["catalog_sessions"] {
		for _, m := range moves {
			if err := announceRekeyTx(tx, m.old, m.new); err != nil {
				return err
			}
		}
	}
	return nil
}

// sessionReferencedTx reports whether id appears in any column that can hold
// a session id, keyed or not: foreign keys, history and ancestry columns, and
// serialized events and receipts.
func sessionReferencedTx(tx *sql.Tx, id string) (bool, error) {
	rows, err := tx.Query(`SELECT m.name,p.name FROM sqlite_master m, pragma_table_info(m.name) p WHERE m.type='table' AND m.name NOT IN ('session_rekeys','sqlite_sequence') AND NOT (m.name='sessions' AND p.name='id') AND (p.name LIKE '%session%' OR p.name IN ('entity_id','forked_from','dedupe_key','payload','receipt'))`)
	if err != nil {
		return false, err
	}
	type reference struct{ table, column string }
	references, err := appendRows(nil, rows, func(row rowScanner) (reference, error) {
		var ref reference
		err := row.Scan(&ref.table, &ref.column)
		return ref, err
	})
	if err != nil {
		return false, err
	}
	for _, ref := range references {
		var found bool
		if err := tx.QueryRow(`SELECT EXISTS(SELECT 1 FROM `+ref.table+` WHERE instr(CAST(`+ref.column+` AS TEXT),?)>0)`, id).Scan(&found); err != nil {
			return false, err
		}
		if found {
			return true, nil
		}
	}
	return false, nil
}

func existingTables(tx *sql.Tx) (map[string]bool, error) {
	rows, err := tx.Query(`SELECT name FROM sqlite_master WHERE type='table'`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	tables := map[string]bool{}
	for rows.Next() {
		var name string
		if err := rows.Scan(&name); err != nil {
			return nil, err
		}
		tables[name] = true
	}
	return tables, rows.Err()
}

func rekeySessionTx(tx *sql.Tx, tables map[string]bool, oldID, newID string) error {
	var exists bool
	if err := tx.QueryRow(`SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?)`, newID).Scan(&exists); err != nil {
		return err
	}
	if !exists {
		columns, err := tableColumns(tx, "sessions")
		if err != nil {
			return err
		}
		selected := make([]string, len(columns))
		for i, column := range columns {
			switch column {
			case "id":
				selected[i] = "?"
			case "bridge":
				selected[i] = "''"
			default:
				selected[i] = column
			}
		}
		if _, err := tx.Exec(`INSERT INTO sessions(`+strings.Join(columns, ",")+`) SELECT `+strings.Join(selected, ",")+` FROM sessions WHERE id=?`, newID, oldID); err != nil {
			return err
		}
	} else if _, err := tx.Exec(`UPDATE sessions SET transcript=CASE WHEN transcript='' THEN (SELECT transcript FROM sessions WHERE id=?1) ELSE transcript END,cwd=CASE WHEN cwd='' THEN (SELECT cwd FROM sessions WHERE id=?1) ELSE cwd END,has_local=MAX(has_local,(SELECT has_local FROM sessions WHERE id=?1)),pinned_at_ms=CASE WHEN pinned_at_ms=0 THEN (SELECT pinned_at_ms FROM sessions WHERE id=?1) ELSE pinned_at_ms END WHERE id=?2`, oldID, newID); err != nil {
		return err
	}
	var hasAlias, hasRuntime, hasJournal, hasCatalog bool
	if err := tx.QueryRow(`SELECT EXISTS(SELECT 1 FROM aliases WHERE session_id=?),EXISTS(SELECT 1 FROM session_runtime WHERE session_id=?),EXISTS(SELECT 1 FROM session_journal_state WHERE session_id=?) OR EXISTS(SELECT 1 FROM session_journal WHERE session_id=?)`, newID, newID, newID, newID).Scan(&hasAlias, &hasRuntime, &hasJournal); err != nil {
		return err
	}
	if tables["catalog_sessions"] {
		if err := tx.QueryRow(`SELECT EXISTS(SELECT 1 FROM catalog_sessions WHERE session_id=?)`, newID).Scan(&hasCatalog); err != nil {
			return err
		}
	}
	type statement struct {
		table, query string
		skip         bool
	}
	statements := []statement{
		{"aliases", `UPDATE aliases SET session_id=?2 WHERE session_id=?1`, hasAlias},
		{"catalog_row_changes", `DELETE FROM catalog_row_changes WHERE session_id=?1`, false},
		{"channel_members", `INSERT OR IGNORE INTO channel_members(channel_id,session_id) SELECT channel_id,?2 FROM channel_members WHERE session_id=?1`, false},
		{"remote_channels", `INSERT OR IGNORE INTO remote_channels(channel_name,home_host_id,session_id) SELECT channel_name,home_host_id,?2 FROM remote_channels WHERE session_id=?1`, false},
		{"coordinator_replaced", `INSERT OR IGNORE INTO coordinator_replaced(session_id,project_id) SELECT ?2,project_id FROM coordinator_replaced WHERE session_id=?1`, false},
		{"coordinators", `UPDATE coordinators SET session_id=?2 WHERE session_id=?1`, false},
		{"coordinator_history", `UPDATE coordinator_history SET session_id=?2 WHERE session_id=?1`, false},
		{"coordinator_history", `UPDATE coordinator_history SET previous_session_id=?2 WHERE previous_session_id=?1`, false},
		{"ledger_grants", `INSERT OR IGNORE INTO ledger_grants(project_key,session_id,since_ms) SELECT project_key,?2,since_ms FROM ledger_grants WHERE session_id=?1`, false},
		{"ledger_grants", `DELETE FROM ledger_grants WHERE session_id=?1`, false},
		{"message_queue", `UPDATE message_queue SET session_id=?2 WHERE session_id=?1`, false},
		{"message_queue", `UPDATE message_queue SET source_session_id=?2 WHERE source_session_id=?1`, false},
		{"trigger_runs", `UPDATE trigger_runs SET session_id=?2 WHERE session_id=?1`, false},
		{"delivery_history", `UPDATE delivery_history SET session_id=?2 WHERE session_id=?1`, false},
		{"delivery_history", `UPDATE delivery_history SET source_session_id=?2 WHERE source_session_id=?1`, false},
		{"api_action_reservations", `UPDATE api_action_reservations SET session_id=?2 WHERE session_id=?1`, false},
		{"api_action_reservations", `UPDATE api_action_reservations SET source_session_id=?2 WHERE source_session_id=?1`, false},
		{"delivery_intents", `UPDATE delivery_intents SET sender_session_id=?2 WHERE sender_session_id=?1`, false},
		{"message_senders", `UPDATE message_senders SET sender_session_id=?2 WHERE sender_session_id=?1`, false},
		{"message_senders_unknown", `INSERT INTO message_senders_unknown(session_id,before_ms) SELECT ?2,before_ms FROM message_senders_unknown WHERE session_id=?1 ON CONFLICT(session_id) DO UPDATE SET before_ms=MAX(before_ms,excluded.before_ms)`, false},
		{"message_senders_unknown", `DELETE FROM message_senders_unknown WHERE session_id=?1`, false},
		{"peer_relay_sockets", `UPDATE peer_relay_sockets SET session_id=?2 WHERE session_id=?1`, false},
		{"delivery_intents", `UPDATE OR IGNORE delivery_intents SET target_session_id=?2 WHERE target_session_id=?1`, false},
		{"session_archive", `UPDATE OR IGNORE session_archive SET session_id=?2 WHERE session_id=?1`, false},
		{"idle_compactions", `UPDATE OR IGNORE idle_compactions SET session_id=?2 WHERE session_id=?1`, false},
		{"turn_ends", `UPDATE OR IGNORE turn_ends SET session_id=?2 WHERE session_id=?1`, false},
		{"turn_ends", `UPDATE turn_ends SET waiting_for=?2 WHERE waiting_for=?1`, false},
		{"turn_waits", `UPDATE OR IGNORE turn_waits SET session_id=?2 WHERE session_id=?1`, false},
		{"turn_waits", `UPDATE turn_waits SET snoozed_by=?2 WHERE snoozed_by=?1`, false},
		{"turn_waits", `UPDATE turn_waits SET told_to=?2 WHERE told_to=?1`, false},
		{"conditions", `UPDATE conditions SET signaled_by=?2 WHERE signaled_by=?1`, false},
		{"asks", `UPDATE asks SET session_id=?2 WHERE session_id=?1`, false},
		{"asks", `UPDATE asks SET routed_to=?2 WHERE routed_to=?1`, false},
		{"approvals", `UPDATE approvals SET session_id=?2 WHERE session_id=?1`, false},
		{"turn_judgments", `UPDATE OR IGNORE turn_judgments SET session_id=?2 WHERE session_id=?1`, false},
		{"session_credentials", `UPDATE OR IGNORE session_credentials SET session_id=?2 WHERE session_id=?1`, false},
		{"session_credentials", `UPDATE OR IGNORE session_credentials SET claimed_session_id=?2 WHERE claimed_session_id=?1`, false},
		{"session_runtime", `UPDATE session_runtime SET session_id=?2 WHERE session_id=?1`, hasRuntime},
		{"session_origins", `INSERT OR IGNORE INTO session_origins(session_id,via,creator_session_id,created_at) SELECT ?2,via,creator_session_id,created_at FROM session_origins WHERE session_id=?1`, false},
		{"session_origins", `UPDATE session_origins SET creator_session_id=?2 WHERE creator_session_id=?1`, false},
		{"tasks", `UPDATE OR IGNORE tasks SET child_session_id=?2 WHERE child_session_id=?1`, false},
		{"tasks", `UPDATE tasks SET parent_session_id=?2 WHERE parent_session_id=?1`, false},
		{"wakeups", `UPDATE wakeups SET source_session_id=?2 WHERE source_session_id=?1`, false},
		{"wakeups", `UPDATE wakeups SET target_session_id=?2 WHERE target_session_id=?1`, false},
		{"work_records", workRecordsRekey, false},
		{"session_prs", `UPDATE OR IGNORE session_prs SET session_id=?2 WHERE session_id=?1`, false},
		{"work_launches", `UPDATE work_launches SET session_id=?2 WHERE session_id=?1`, false},
		{"session_ceilings", `INSERT OR IGNORE INTO session_ceilings(session_id,ceiling) SELECT ?2,ceiling FROM session_ceilings WHERE session_id=?1`, false},
		{"session_accounts", `INSERT OR IGNORE INTO session_accounts(session_id,pin) SELECT ?2,pin FROM session_accounts WHERE session_id=?1`, false},
		{"session_launches", `INSERT OR IGNORE INTO session_launches(session_id,proxy,why,at_ms) SELECT ?2,proxy,why,at_ms FROM session_launches WHERE session_id=?1`, false},
		{"session_codex_config", `INSERT OR IGNORE INTO session_codex_config(session_id,overrides,updated_at_ms) SELECT ?2,overrides,updated_at_ms FROM session_codex_config WHERE session_id=?1`, false},
		{"codex_read_states", `UPDATE OR IGNORE codex_read_states SET session_id=?2 WHERE session_id=?1`, false},
		{"limit_resumes", `UPDATE OR IGNORE limit_resumes SET session_id=?2 WHERE session_id=?1`, false},
		{"usage_limit_reads", `UPDATE OR IGNORE usage_limit_reads SET session_id=?2 WHERE session_id=?1`, false},
		{"decision_dismissals", `INSERT OR IGNORE INTO decision_dismissals(session_id,state_key,dismissed_at_ms) SELECT ?2,state_key,dismissed_at_ms FROM decision_dismissals WHERE session_id=?1`, false},
		{"decision_dismissals", `DELETE FROM decision_dismissals WHERE session_id=?1`, false},
		{"move_dropped_relays", `UPDATE move_dropped_relays SET session_id=?2 WHERE session_id=?1`, false},
		{"move_dropped_relays", `UPDATE move_dropped_relays SET to_session=?2 WHERE to_session=?1`, false},
		{"session_context", `INSERT OR IGNORE INTO session_context(session_id,fingerprint,start_key,context_key,delivered_at_ms) SELECT ?2,fingerprint,start_key,context_key,delivered_at_ms FROM session_context WHERE session_id=?1`, false},
		{"session_journal_state", `UPDATE session_journal_state SET session_id=?2 WHERE session_id=?1`, hasJournal},
		{"session_journal", `UPDATE session_journal SET session_id=?2 WHERE session_id=?1`, hasJournal},
		{"session_journal_bodies", `UPDATE session_journal_bodies SET session_id=?2 WHERE session_id=?1`, hasJournal},
		{"session_journal_body_tail", `UPDATE session_journal_body_tail SET session_id=?2 WHERE session_id=?1`, hasJournal},
		{"catalog_sessions", `UPDATE catalog_sessions SET session_id=?2,projection_fingerprint='' WHERE session_id=?1`, hasCatalog},
		{"host_queue_dirty", `INSERT OR IGNORE INTO host_queue_dirty(session_id) SELECT ?2 FROM host_queue_dirty WHERE session_id=?1`, false},
		{"host_queue_dirty", `DELETE FROM host_queue_dirty WHERE session_id=?1`, false},
		{"sessions", `UPDATE sessions SET parent_session_id=?2 WHERE parent_session_id=?1 AND parent_session_id<>''`, false},
		{"sessions", `UPDATE sessions SET root_session_id=?2 WHERE root_session_id=?1 AND root_session_id<>''`, false},
		{"sessions", `UPDATE sessions SET forked_from=?2 WHERE forked_from=?1`, false},
	}
	for _, query := range routeMoves {
		statements = append(statements, statement{"routes", query, false})
	}
	for _, s := range statements {
		if s.skip || !tables[s.table] {
			continue
		}
		if _, err := tx.Exec(s.query, oldID, newID); err != nil {
			return fmt.Errorf("%s: %w", s.table, err)
		}
	}
	if tables["coordinators"] && tables["catalog_events"] {
		if err := publishSessionCoordinatorTx(tx, newID); err != nil {
			return err
		}
	}
	if _, err := tx.Exec(`DELETE FROM sessions WHERE id=?`, oldID); err != nil {
		return err
	}
	_, err := tx.Exec(`INSERT INTO session_rekeys(old_id,new_id) VALUES(?,?) ON CONFLICT(old_id) DO UPDATE SET new_id=excluded.new_id`, oldID, newID)
	return err
}

// routeMoves point the relay routes of session ?1 at session ?2, dropping a
// route the move turns into a session relaying to itself and any route it
// duplicates.
var routeMoves = []string{
	`UPDATE routes SET from_session=?2 WHERE from_session=?1`,
	`UPDATE routes SET to_session=?2 WHERE to_session=?1`,
	`DELETE FROM routes WHERE from_session=to_session AND from_session=?2`,
	`DELETE FROM routes WHERE id NOT IN (SELECT MIN(id) FROM routes GROUP BY from_session,to_session,IFNULL(channel_id,''),pattern,handoff,once_only,active,event_cursor,last_goal_key,paused_at_ms) AND (from_session=?2 OR to_session=?2)`,
}

func tableColumns(tx *sql.Tx, table string) ([]string, error) {
	return queryRows(tx, nil, scanString, `SELECT name FROM pragma_table_info(?)`, table)
}

func rewriteSerializedTx(tx *sql.Tx, table string, wanted []string, replacer *strings.Replacer) error {
	present, err := tableColumns(tx, table)
	if err != nil {
		return err
	}
	var columns, selected []string
	for _, column := range present {
		if slices.Contains(wanted, column) {
			columns = append(columns, column)
			selected = append(selected, `CAST(`+column+` AS TEXT)`)
		}
	}
	if len(columns) == 0 {
		return nil
	}
	rows, err := tx.Query(`SELECT rowid,` + strings.Join(selected, ",") + ` FROM ` + table)
	if err != nil {
		return err
	}
	type update struct {
		rowid  int64
		values []any
	}
	var updates []update
	for rows.Next() {
		var rowid int64
		values := make([]sql.NullString, len(columns))
		targets := []any{&rowid}
		for i := range values {
			targets = append(targets, &values[i])
		}
		if err := rows.Scan(targets...); err != nil {
			rows.Close()
			return err
		}
		changed := false
		next := make([]any, len(columns))
		for i, value := range values {
			replaced := replacer.Replace(value.String)
			changed = changed || replaced != value.String
			if columns[i] == "payload" || columns[i] == "receipt" {
				next[i] = []byte(replaced)
			} else {
				next[i] = replaced
			}
		}
		if changed {
			updates = append(updates, update{rowid, next})
		}
	}
	if err := rows.Close(); err != nil {
		return err
	}
	assignments := make([]string, len(columns))
	for i, column := range columns {
		assignments[i] = column + `=?`
	}
	for _, u := range updates {
		if _, err := tx.Exec(`UPDATE OR REPLACE `+table+` SET `+strings.Join(assignments, ",")+` WHERE rowid=?`, append(u.values, u.rowid)...); err != nil {
			return err
		}
	}
	return nil
}

func announceRekeyTx(tx *sql.Tx, oldID, newID string) error {
	payload, err := json.Marshal(map[string]string{"sessionId": oldID, "surface": string(surface.KindClaude), "reason": "rekeyed", "rekeyedTo": newID})
	if err != nil {
		return err
	}
	_, _, err = appendCatalogEventTx(tx, CatalogEvent{DedupeKey: "session.removed:" + oldID + ":rekeyed", Type: "session.removed", EntityID: oldID, Payload: payload})
	return err
}

// SessionRekeys maps each id retired by a rekey to the id the session
// continues under.
func (r *Registry) SessionRekeys() (map[string]string, error) {
	rows, err := r.read.Query(`SELECT old_id,new_id FROM session_rekeys`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	rekeys := map[string]string{}
	for rows.Next() {
		var oldID, newID string
		if err := rows.Scan(&oldID, &newID); err != nil {
			return nil, err
		}
		rekeys[oldID] = newID
	}
	return rekeys, rows.Err()
}
