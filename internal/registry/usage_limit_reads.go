package registry

// UsageLimitRead is a transcript as it stood when it was last searched for a
// usage-limit stop, and the rules that searched it.
type UsageLimitRead struct {
	Transcript string
	ModifiedNS int64
	Size       int64
	Rules      int
}

func (r *Registry) UsageLimitReads() (map[string]UsageLimitRead, error) {
	rows, err := r.read.Query(`SELECT session_id,transcript,modified_ns,size,rules FROM usage_limit_reads`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	reads := map[string]UsageLimitRead{}
	for rows.Next() {
		var id string
		var read UsageLimitRead
		if err := rows.Scan(&id, &read.Transcript, &read.ModifiedNS, &read.Size, &read.Rules); err != nil {
			return nil, err
		}
		reads[id] = read
	}
	return reads, rows.Err()
}

func (r *Registry) SaveUsageLimitReads(reads map[string]UsageLimitRead) error {
	if len(reads) == 0 {
		return nil
	}
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	for id, read := range reads {
		if _, err := tx.Exec(`INSERT INTO usage_limit_reads(session_id,transcript,modified_ns,size,rules) SELECT id,?2,?3,?4,?5 FROM sessions WHERE id=?1
			ON CONFLICT(session_id) DO UPDATE SET transcript=excluded.transcript,modified_ns=excluded.modified_ns,size=excluded.size,rules=excluded.rules`,
			id, read.Transcript, read.ModifiedNS, read.Size, read.Rules); err != nil {
			return err
		}
	}
	return tx.Commit()
}
